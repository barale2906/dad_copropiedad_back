//! Código de registro y autorregistro de asistentes (presenciales, virtuales y mixtas).
//!
//! Sin sesión (el código del inmueble que va en el cuerpo es la credencial): la ficha de la
//! asamblea, el envío del autorregistro y la consulta de su estado. Con sesión, la mesa lista los
//! autorregistros, los aprueba o rechaza, y quien convoca imprime la hoja de códigos o los
//! regenera.

use application::{
    casos_uso::asambleas::autorregistro::{
        self as uc, AprobacionAutorregistro, CorreccionAutorregistro, EstadoRegistroPublico,
        FichaRegistroPublico, FilaAutorregistro, SolicitudAutorregistro,
    },
    puertos::{RelojSistema, asambleas::Autorregistro},
};
use axum::{
    extract::State,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use domain::{
    ArchivoId, AutorregistroId, EstadoAutorregistro, FormaAsistencia, Modalidad, ReunionId,
    TipoReunion,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};
use uuid::Uuid;

use super::dto::RegistroRespuesta;
use crate::{
    error::{ApiResult, ErrorRespuesta},
    extractores::{Json, Path},
    limite::LimitePublico,
    openapi::ETIQUETA_ASAMBLEAS,
    sesion::{EnCopropiedad, EnCopropiedadPublica},
    state::AppState,
};

pub fn rutas() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(ficha_publica))
        .routes(routes!(autorregistrar))
        .routes(routes!(estado_autorregistro))
        .routes(routes!(listar))
        .routes(routes!(corregir))
        .routes(routes!(aprobar))
        .routes(routes!(rechazar))
        .routes(routes!(hoja_codigos))
        .routes(routes!(regenerar_codigos))
}

// ---------------------------------------------------------------------------------------------
// Página pública
// ---------------------------------------------------------------------------------------------

/// Lo que la página de registro muestra de la asamblea.
#[derive(Debug, Serialize, ToSchema)]
pub struct FichaRegistroRespuesta {
    /// Copropiedad que convoca.
    pub copropiedad: String,
    pub titulo: String,
    #[schema(value_type = crate::esquemas::TipoReunion)]
    pub tipo: TipoReunion,
    #[schema(value_type = crate::esquemas::Modalidad)]
    pub modalidad: Modalidad,
    pub fecha_programada: DateTime<Utc>,
    pub lugar: Option<String>,
    /// Si todavía se puede enviar un registro (la asamblea está convocada o con registro abierto).
    pub acepta_registro: bool,
}

impl From<FichaRegistroPublico> for FichaRegistroRespuesta {
    fn from(f: FichaRegistroPublico) -> Self {
        Self {
            copropiedad: f.copropiedad,
            titulo: f.reunion.titulo,
            tipo: f.reunion.tipo,
            modalidad: f.reunion.modalidad,
            fecha_programada: f.reunion.fecha_programada,
            lugar: f.reunion.lugar,
            acepta_registro: f.acepta_registro,
        }
    }
}

/// La asamblea de la página pública de registro (toda asamblea con registro; no la consulta por escrito).
#[utoipa::path(
    operation_id = "ver_registro_publico",
    get,
    path = "/asambleas/{reunion_id}/registro-publico",
    tag = ETIQUETA_ASAMBLEAS,
    params(("copropiedad_id" = Uuid, Path, description = "Copropiedad"), ("reunion_id" = Uuid, Path, description = "Reunión")),
    responses(
        (status = OK, description = "Asamblea", body = FichaRegistroRespuesta),
        (status = NOT_FOUND, description = "No existe, es presencial o sigue en borrador (`no_encontrado`)", body = ErrorRespuesta),
        (status = TOO_MANY_REQUESTS, description = "Demasiadas peticiones desde esta IP (`demasiadas_peticiones`, cabecera `Retry-After`)", body = ErrorRespuesta),
    )
)]
pub async fn ficha_publica(
    _limite: LimitePublico,
    State(state): State<AppState>,
    en: EnCopropiedadPublica,
    Path(ruta): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<FichaRegistroRespuesta>> {
    let f = uc::ver_registro_publico(
        &state.unidad,
        &RelojSistema,
        &en.ctx,
        ReunionId::from_uuid(ruta.1),
    )
    .await?;
    Ok(Json(f.into()))
}

/// Lo que la persona escribe para registrarse.
#[derive(Debug, Deserialize, ToSchema)]
pub struct AutorregistroPeticion {
    /// Código del inmueble, como figura en la convocatoria.
    #[schema(example = "T1-1101")]
    pub codigo_bien: String,
    /// Código de registro que recibió con la convocatoria.
    #[schema(example = "1025")]
    pub codigo: String,
    pub nombre: String,
    #[schema(example = "1010123456")]
    pub documento: String,
    /// Celular (10 dígitos o con indicativo). Con el correo, al menos uno de los dos.
    #[schema(example = "3001234567")]
    pub telefono: Option<String>,
    pub correo: Option<String>,
    /// `salon` o `videollamada`. Obligatoria en una asamblea mixta; en las demás se ignora.
    #[schema(value_type = Option<crate::esquemas::FormaAsistencia>)]
    pub asistencia: Option<FormaAsistencia>,
}

/// Lo que se devuelve al registrarse: solo el estado, nunca los datos de otros.
#[derive(Debug, Serialize, ToSchema)]
pub struct AutorregistroRespuesta {
    #[schema(value_type = crate::esquemas::EstadoAutorregistro)]
    pub estado: EstadoAutorregistro,
    /// Inmueble al que quedó asociado el registro.
    pub codigo_bien: String,
    pub creado_en: DateTime<Utc>,
}

impl From<Autorregistro> for AutorregistroRespuesta {
    fn from(a: Autorregistro) -> Self {
        Self {
            estado: a.estado,
            codigo_bien: a.codigo_bien,
            creado_en: a.creado_en,
        }
    }
}

/// La persona se registra con el código de su inmueble. Queda **pendiente** hasta que la mesa lo
/// valide y no recibe ningún mensaje antes. Tres fallos seguidos con el código de un inmueble lo
/// bloquean 15 minutos.
#[utoipa::path(
    operation_id = "autorregistrar_asistente",
    post,
    path = "/asambleas/{reunion_id}/autorregistro",
    tag = ETIQUETA_ASAMBLEAS,
    params(("copropiedad_id" = Uuid, Path, description = "Copropiedad"), ("reunion_id" = Uuid, Path, description = "Reunión")),
    request_body = AutorregistroPeticion,
    responses(
        (status = CREATED, description = "Registro recibido, pendiente de la mesa", body = AutorregistroRespuesta),
        (status = UNPROCESSABLE_ENTITY, description = "Inmueble o código no válidos (mismo mensaje para ambos) o faltan datos, como la forma de asistir en una mixta (`validacion`)", body = ErrorRespuesta),
        (status = CONFLICT, description = "La asamblea no recibe registros por este medio o el inmueble ya tiene uno (`conflicto`)", body = ErrorRespuesta),
        (status = TOO_MANY_REQUESTS, description = "Inmueble bloqueado por tres fallos (`demasiados_intentos`) o demasiadas peticiones desde esta IP (`demasiadas_peticiones`)", body = ErrorRespuesta),
    )
)]
pub async fn autorregistrar(
    _limite: LimitePublico,
    State(state): State<AppState>,
    en: EnCopropiedadPublica,
    Path(ruta): Path<(Uuid, Uuid)>,
    Json(p): Json<AutorregistroPeticion>,
) -> ApiResult<(StatusCode, Json<AutorregistroRespuesta>)> {
    let a = uc::autorregistrar(
        &state.unidad,
        &RelojSistema,
        &en.ctx,
        SolicitudAutorregistro {
            reunion_id: ReunionId::from_uuid(ruta.1),
            codigo_bien: p.codigo_bien,
            codigo: p.codigo,
            nombre: p.nombre,
            documento: p.documento,
            telefono: p.telefono,
            correo: p.correo,
            asistencia: p.asistencia,
        },
    )
    .await?;
    Ok((StatusCode::CREATED, Json(a.into())))
}

/// Inmueble y código para consultar el estado de un registro.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ConsultaRegistroPeticion {
    #[schema(example = "T1-1101")]
    pub codigo_bien: String,
    #[schema(example = "1025")]
    pub codigo: String,
}

/// Estado del registro de un inmueble.
#[derive(Debug, Serialize, ToSchema)]
pub struct EstadoRegistroRespuesta {
    #[schema(value_type = crate::esquemas::EstadoAutorregistro)]
    pub estado: EstadoAutorregistro,
    /// Motivo con que la mesa lo rechazó.
    pub motivo: Option<String>,
    /// Papeleta virtual para entrar y votar, solo cuando está aprobado. Cada consulta entrega una
    /// nueva y deja sin efecto la anterior.
    pub token_papeleta: Option<String>,
}

impl From<EstadoRegistroPublico> for EstadoRegistroRespuesta {
    fn from(e: EstadoRegistroPublico) -> Self {
        Self {
            estado: e.estado,
            motivo: e.motivo,
            token_papeleta: e.token_papeleta,
        }
    }
}

/// Consulta el estado del registro de un inmueble con su código. Si la mesa ya lo aprobó entrega
/// la papeleta virtual con la que la persona entra a la asamblea y vota.
#[utoipa::path(
    operation_id = "consultar_autorregistro",
    post,
    path = "/asambleas/{reunion_id}/autorregistro/estado",
    tag = ETIQUETA_ASAMBLEAS,
    params(("copropiedad_id" = Uuid, Path, description = "Copropiedad"), ("reunion_id" = Uuid, Path, description = "Reunión")),
    request_body = ConsultaRegistroPeticion,
    responses(
        (status = OK, description = "Estado del registro", body = EstadoRegistroRespuesta),
        (status = UNPROCESSABLE_ENTITY, description = "Inmueble o código no válidos (`validacion`)", body = ErrorRespuesta),
        (status = NOT_FOUND, description = "El inmueble no tiene registro (`no_encontrado`)", body = ErrorRespuesta),
        (status = TOO_MANY_REQUESTS, description = "Inmueble bloqueado por tres fallos (`demasiados_intentos`) o demasiadas peticiones desde esta IP (`demasiadas_peticiones`)", body = ErrorRespuesta),
    )
)]
pub async fn estado_autorregistro(
    _limite: LimitePublico,
    State(state): State<AppState>,
    en: EnCopropiedadPublica,
    Path(ruta): Path<(Uuid, Uuid)>,
    Json(p): Json<ConsultaRegistroPeticion>,
) -> ApiResult<Json<EstadoRegistroRespuesta>> {
    let e = uc::consultar_autorregistro(
        &state.unidad,
        &RelojSistema,
        &en.ctx,
        ReunionId::from_uuid(ruta.1),
        &p.codigo_bien,
        &p.codigo,
    )
    .await?;
    Ok(Json(e.into()))
}

// ---------------------------------------------------------------------------------------------
// Mesa
// ---------------------------------------------------------------------------------------------

/// Autorregistro con lo que la mesa necesita para validarlo.
#[derive(Debug, Serialize, ToSchema)]
pub struct FilaAutorregistroRespuesta {
    pub id: Uuid,
    #[schema(value_type = crate::esquemas::EstadoAutorregistro)]
    pub estado: EstadoAutorregistro,
    /// Inmueble.
    pub codigo_bien: String,
    /// Nombre que escribió quien se registró (dato personal).
    pub nombre: String,
    /// Documento que escribió (dato personal).
    pub documento: String,
    pub telefono: Option<String>,
    pub correo: Option<String>,
    /// Cómo dijo que asistirá; la mesa decide al aprobar. `null` en registros antiguos.
    #[schema(value_type = Option<crate::esquemas::FormaAsistencia>)]
    pub asistencia: Option<FormaAsistencia>,
    pub creado_en: DateTime<Utc>,
    pub resuelto_en: Option<DateTime<Utc>>,
    /// Motivo con que se rechazó.
    pub motivo: Option<String>,
    /// Representante del inmueble en el padrón, para compararlo.
    pub representante_nombre: Option<String>,
    /// Documento del representante, solo sus cuatro últimos caracteres.
    pub representante_documento: Option<String>,
    /// El documento escrito es el del representante: entra como propietario. Si no, como
    /// apoderado y la mesa debe tener el poder.
    pub documento_coincide: bool,
}

impl From<FilaAutorregistro> for FilaAutorregistroRespuesta {
    fn from(f: FilaAutorregistro) -> Self {
        let a = f.autorregistro;
        Self {
            id: a.id.as_uuid(),
            estado: a.estado,
            codigo_bien: a.codigo_bien,
            nombre: a.nombre,
            documento: a.documento,
            telefono: a.telefono,
            correo: a.correo,
            asistencia: a.asistencia,
            creado_en: a.creado_en,
            resuelto_en: a.resuelto_en,
            motivo: a.motivo,
            representante_nombre: f.representante_nombre,
            representante_documento: f.representante_documento,
            documento_coincide: f.documento_coincide,
        }
    }
}

/// Autorregistros de la asamblea, los más recientes primero.
#[utoipa::path(
    operation_id = "listar_autorregistros",
    get,
    path = "/asambleas/{reunion_id}/autorregistros",
    tag = ETIQUETA_ASAMBLEAS,
    security(("bearer" = [])),
    params(("copropiedad_id" = Uuid, Path, description = "Copropiedad"), ("reunion_id" = Uuid, Path, description = "Reunión")),
    responses(
        (status = OK, description = "Autorregistros", body = Vec<FilaAutorregistroRespuesta>),
        (status = FORBIDDEN, description = "Sin `asambleas.registrar` (`sin_permiso`) o módulo no contratado (`modulo_no_habilitado`)", body = ErrorRespuesta),
    )
)]
pub async fn listar(
    State(state): State<AppState>,
    en: EnCopropiedad,
    Path(ruta): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<FilaAutorregistroRespuesta>>> {
    let filas = uc::listar_autorregistros(
        &state.unidad,
        &RelojSistema,
        &en.ctx,
        ReunionId::from_uuid(ruta.1),
    )
    .await?;
    Ok(Json(filas.into_iter().map(Into::into).collect()))
}

/// Datos corregidos de un autorregistro pendiente.
#[derive(Debug, Deserialize, ToSchema)]
#[schema(as = CorreccionAutorregistroPeticion)]
pub struct CorreccionPeticion {
    /// Nombre completo (dato personal).
    #[schema(example = "María Pérez")]
    pub nombre: String,
    /// Documento de identidad (dato personal).
    #[schema(example = "52123456")]
    pub documento: String,
    /// Celular; con el correo, al menos uno de los dos.
    pub telefono: Option<String>,
    pub correo: Option<String>,
}

/// Corrige los datos de un registro adelantado que sigue pendiente (un documento o un celular
/// mal escritos) para poder aprobarlo. Reemplaza los cuatro datos; con el documento corregido, la
/// aprobación lo compara de nuevo con el representante del padrón.
#[utoipa::path(
    operation_id = "corregir_autorregistro",
    patch,
    path = "/asambleas/{reunion_id}/autorregistros/{autorregistro_id}",
    tag = ETIQUETA_ASAMBLEAS,
    security(("bearer" = [])),
    params(("copropiedad_id" = Uuid, Path, description = "Copropiedad"), ("reunion_id" = Uuid, Path, description = "Reunión"), ("autorregistro_id" = Uuid, Path, description = "Autorregistro")),
    request_body = CorreccionPeticion,
    responses(
        (status = NO_CONTENT, description = "Corregido"),
        (status = NOT_FOUND, description = "No existe (`no_encontrado`)", body = ErrorRespuesta),
        (status = CONFLICT, description = "Ya estaba aprobado o rechazado (`conflicto`)", body = ErrorRespuesta),
        (status = UNPROCESSABLE_ENTITY, description = "Nombre, documento o contacto inválidos (`validacion`)", body = ErrorRespuesta),
        (status = FORBIDDEN, description = "Sin `asambleas.registrar` (`sin_permiso`) o módulo no contratado (`modulo_no_habilitado`)", body = ErrorRespuesta),
    )
)]
pub async fn corregir(
    State(state): State<AppState>,
    en: EnCopropiedad,
    Path(ruta): Path<(Uuid, Uuid, Uuid)>,
    Json(p): Json<CorreccionPeticion>,
) -> ApiResult<StatusCode> {
    uc::corregir_autorregistro(
        &state.unidad,
        &RelojSistema,
        &en.ctx,
        ReunionId::from_uuid(ruta.1),
        AutorregistroId::from_uuid(ruta.2),
        CorreccionAutorregistro {
            nombre: p.nombre,
            documento: p.documento,
            telefono: p.telefono,
            correo: p.correo,
        },
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Aprobación de un autorregistro.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[schema(as = AprobacionAutorregistroPeticion)]
pub struct AprobacionPeticion {
    /// Foto o PDF del poder subido con `POST /archivos`; obligatorio si el documento escrito no
    /// es el del representante y la asamblea exige el soporte.
    pub soporte_archivo_id: Option<Uuid>,
    /// `true` si el poder se entregó en físico o por WhatsApp: cumple la exigencia de soporte sin
    /// archivo y queda pendiente de verificar. Con archivo se ignora.
    #[serde(default)]
    pub soporte_aparte: bool,
    /// `true` si la persona está en la sala: se registra presente y cuenta para el quórum al
    /// aprobar (exige el registro abierto). En una presencial se asume siempre; en una mixta la
    /// mesa lo elige; en una virtual se rechaza (`validacion`).
    #[serde(default)]
    pub en_sala: bool,
    /// Con el registro cerrado, quién autoriza que esta persona entre: la mesa (con
    /// `asambleas.conducir`) le abre el registro un momento y queda como asistente tardío.
    pub autorizacion_tardio: Option<super::dto::AutorizacionRegistroPeticion>,
}

/// Aprueba el autorregistro y crea al asistente. Con la asamblea abierta le sale la confirmación
/// de WhatsApp; con ella todavía convocada no sale nada hasta abrir el registro.
#[utoipa::path(
    operation_id = "aprobar_autorregistro",
    post,
    path = "/asambleas/{reunion_id}/autorregistros/{autorregistro_id}/aprobar",
    tag = ETIQUETA_ASAMBLEAS,
    security(("bearer" = [])),
    params(("copropiedad_id" = Uuid, Path, description = "Copropiedad"), ("reunion_id" = Uuid, Path, description = "Reunión"), ("autorregistro_id" = Uuid, Path, description = "Autorregistro")),
    request_body = AprobacionPeticion,
    responses(
        (status = OK, description = "Asistente creado", body = RegistroRespuesta),
        (status = CONFLICT, description = "Ya resuelto, el bien lo representa otro asistente o el apoderado supera los límites (`conflicto`)", body = ErrorRespuesta),
        (status = UNPROCESSABLE_ENTITY, description = "Falta el soporte del poder o la autorización no dice quién autoriza (`validacion`)", body = ErrorRespuesta),
        (status = FORBIDDEN, description = "Sin `asambleas.registrar` (o `asambleas.conducir` con `autorizacion_tardio`) (`sin_permiso`) o módulo no contratado (`modulo_no_habilitado`)", body = ErrorRespuesta),
    )
)]
pub async fn aprobar(
    State(state): State<AppState>,
    en: EnCopropiedad,
    Path(ruta): Path<(Uuid, Uuid, Uuid)>,
    Json(p): Json<AprobacionPeticion>,
) -> ApiResult<Json<RegistroRespuesta>> {
    let r = uc::aprobar_autorregistro(
        &state.unidad,
        &RelojSistema,
        &en.ctx,
        ReunionId::from_uuid(ruta.1),
        AutorregistroId::from_uuid(ruta.2),
        AprobacionAutorregistro {
            soporte: p.soporte_archivo_id.map(ArchivoId::from_uuid),
            soporte_aparte: p.soporte_aparte,
            en_sala: p.en_sala,
            autorizacion_tardio: p.autorizacion_tardio.map(TryInto::try_into).transpose()?,
        },
        state.url_web.as_deref(),
    )
    .await?;
    Ok(Json(r.into()))
}

/// Rechazo de un autorregistro.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[schema(as = RechazoAutorregistroPeticion)]
pub struct RechazoPeticion {
    /// Por qué se rechaza (opcional; lo ve quien consulte el estado).
    #[schema(example = "El documento no corresponde al propietario")]
    pub motivo: Option<String>,
}

/// Rechaza el autorregistro: el inmueble queda libre para otro registro.
#[utoipa::path(
    operation_id = "rechazar_autorregistro",
    post,
    path = "/asambleas/{reunion_id}/autorregistros/{autorregistro_id}/rechazar",
    tag = ETIQUETA_ASAMBLEAS,
    security(("bearer" = [])),
    params(("copropiedad_id" = Uuid, Path, description = "Copropiedad"), ("reunion_id" = Uuid, Path, description = "Reunión"), ("autorregistro_id" = Uuid, Path, description = "Autorregistro")),
    request_body = RechazoPeticion,
    responses(
        (status = NO_CONTENT, description = "Rechazado"),
        (status = CONFLICT, description = "Ya estaba resuelto (`conflicto_estado`)", body = ErrorRespuesta),
        (status = FORBIDDEN, description = "Sin `asambleas.registrar` (`sin_permiso`) o módulo no contratado (`modulo_no_habilitado`)", body = ErrorRespuesta),
    )
)]
pub async fn rechazar(
    State(state): State<AppState>,
    en: EnCopropiedad,
    Path(ruta): Path<(Uuid, Uuid, Uuid)>,
    Json(p): Json<RechazoPeticion>,
) -> ApiResult<StatusCode> {
    uc::rechazar_autorregistro(
        &state.unidad,
        &RelojSistema,
        &en.ctx,
        ReunionId::from_uuid(ruta.1),
        AutorregistroId::from_uuid(ruta.2),
        p.motivo.as_deref(),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------------------------
// Códigos
// ---------------------------------------------------------------------------------------------

/// Hoja de códigos de registro (PDF): una tarjeta por propietario para recortar y entregar a
/// quien no tiene correo.
#[utoipa::path(
    operation_id = "hoja_codigos_registro",
    get,
    path = "/asambleas/{reunion_id}/codigos-registro/hoja",
    tag = ETIQUETA_ASAMBLEAS,
    security(("bearer" = [])),
    params(("copropiedad_id" = Uuid, Path, description = "Copropiedad"), ("reunion_id" = Uuid, Path, description = "Reunión")),
    responses(
        (status = OK, description = "PDF", content_type = "application/pdf", body = Vec<u8>),
        (status = CONFLICT, description = "La reunión aún no tiene códigos: se generan al convocar (`conflicto`)", body = ErrorRespuesta),
        (status = FORBIDDEN, description = "Sin `asambleas.convocar` (`sin_permiso`) o módulo no contratado (`modulo_no_habilitado`)", body = ErrorRespuesta),
    )
)]
pub async fn hoja_codigos(
    State(state): State<AppState>,
    en: EnCopropiedad,
    Path(ruta): Path<(Uuid, Uuid)>,
) -> ApiResult<Response> {
    let bytes = uc::hoja_codigos(
        &state.unidad,
        &state.actas,
        &RelojSistema,
        &en.ctx,
        ReunionId::from_uuid(ruta.1),
        state.url_web.as_deref(),
    )
    .await?;
    Ok((
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/pdf"),
            ),
            (
                header::CONTENT_DISPOSITION,
                HeaderValue::from_static("attachment; filename=\"codigos-registro.pdf\""),
            ),
        ],
        bytes,
    )
        .into_response())
}

/// Cuántos códigos se generaron.
#[derive(Debug, Serialize, ToSchema)]
pub struct CodigosRegeneradosRespuesta {
    /// Bienes a los que se les generó un código nuevo.
    pub bienes: u32,
}

/// Vuelve a generar todos los códigos de la asamblea (p. ej. si se filtraron): los anteriores
/// dejan de valer, así que hay que reenviar la convocatoria o reimprimir la hoja.
#[utoipa::path(
    operation_id = "regenerar_codigos_registro",
    post,
    path = "/asambleas/{reunion_id}/codigos-registro/regenerar",
    tag = ETIQUETA_ASAMBLEAS,
    security(("bearer" = [])),
    params(("copropiedad_id" = Uuid, Path, description = "Copropiedad"), ("reunion_id" = Uuid, Path, description = "Reunión")),
    responses(
        (status = OK, description = "Códigos regenerados", body = CodigosRegeneradosRespuesta),
        (status = CONFLICT, description = "La reunión no está convocada ni en registro (`conflicto`)", body = ErrorRespuesta),
        (status = FORBIDDEN, description = "Sin `asambleas.convocar` (`sin_permiso`) o módulo no contratado (`modulo_no_habilitado`)", body = ErrorRespuesta),
    )
)]
pub async fn regenerar_codigos(
    State(state): State<AppState>,
    en: EnCopropiedad,
    Path(ruta): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<CodigosRegeneradosRespuesta>> {
    let n = uc::regenerar_codigos(
        &state.unidad,
        &RelojSistema,
        &en.ctx,
        ReunionId::from_uuid(ruta.1),
    )
    .await?;
    Ok(Json(CodigosRegeneradosRespuesta { bienes: n }))
}
