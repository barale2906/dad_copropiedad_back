//! Página personal de la convocatoria (`/recibo-convocatoria`, sin sesión): el token del único
//! enlace que trae el correo (o el WhatsApp), en la cabecera `X-Recibo`, es la credencial. El
//! correo no tiene acuse de lectura; confirmar aquí es la prueba de que la persona la recibió.
//! Trae además sus inmuebles con el código de registro, para registrarse en la misma pantalla.
//!
//! La web abre el enlace con `GET` (que no cambia nada, para que los escáneres de correo no
//! confirmen por la persona) y confirma con `POST` cuando la persona pulsa el botón.

use application::{
    casos_uso::asambleas::reuniones::{self as uc, BienDeConvocatoria, ReciboDeConvocatoria},
    puertos::RelojSistema,
};
use axum::extract::State;
use chrono::{DateTime, Utc};
use domain::{EstadoAutorregistro, Modalidad, TipoReunion};
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};
use uuid::Uuid;

use crate::{
    error::{ApiResult, ErrorRespuesta},
    extractores::Json,
    limite::LimitePublico,
    openapi::ETIQUETA_ASAMBLEAS,
    sesion::ReciboConvocatoria,
    state::AppState,
};

pub fn rutas() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(ver, confirmar))
}

/// Inmueble de quien abre el enlace, con lo que necesita para registrarse sin escribir códigos.
#[derive(Debug, Serialize, ToSchema)]
pub struct BienConvocatoriaRespuesta {
    #[schema(example = "T1-1101")]
    pub codigo_bien: String,
    /// Código de registro vigente: se envía en `POST …/autorregistro` y `…/autorregistro/estado`.
    #[schema(example = "1025")]
    pub codigo_registro: String,
    /// Estado de su registro adelantado; `null` si no hay.
    #[schema(value_type = Option<crate::esquemas::EstadoAutorregistro>)]
    pub registro: Option<EstadoAutorregistro>,
    /// Ya lo representa un asistente (lo registró la mesa o se aprobó su registro).
    pub representado: bool,
}

impl From<BienDeConvocatoria> for BienConvocatoriaRespuesta {
    fn from(b: BienDeConvocatoria) -> Self {
        Self {
            codigo_bien: b.codigo_bien,
            codigo_registro: b.codigo_registro,
            registro: b.registro,
            representado: b.representado,
        }
    }
}

/// Lo que ve la persona al abrir su enlace personal.
#[derive(Debug, Serialize, ToSchema)]
pub struct ReciboConvocatoriaRespuesta {
    pub reunion_id: Uuid,
    /// Copropiedad que convoca.
    pub copropiedad: String,
    pub titulo: String,
    #[schema(value_type = crate::esquemas::TipoReunion)]
    pub tipo: TipoReunion,
    #[schema(value_type = crate::esquemas::Modalidad)]
    pub modalidad: Modalidad,
    pub fecha_programada: DateTime<Utc>,
    pub lugar: Option<String>,
    /// Cuándo confirmó que recibió la convocatoria; `null` si todavía no.
    pub recibido_en: Option<DateTime<Utc>>,
    /// Si todavía puede adelantar el registro.
    pub acepta_registro: bool,
    /// Los inmuebles que representa en el padrón (vacío en una consulta por escrito).
    pub bienes: Vec<BienConvocatoriaRespuesta>,
}

impl From<ReciboDeConvocatoria> for ReciboConvocatoriaRespuesta {
    fn from(r: ReciboDeConvocatoria) -> Self {
        Self {
            reunion_id: r.reunion.id.as_uuid(),
            copropiedad: r.copropiedad,
            titulo: r.reunion.titulo,
            tipo: r.reunion.tipo,
            modalidad: r.reunion.modalidad,
            fecha_programada: r.reunion.fecha_programada,
            lugar: r.reunion.lugar,
            recibido_en: r.recibido_en,
            acepta_registro: r.acepta_registro,
            bienes: r.bienes.into_iter().map(Into::into).collect(),
        }
    }
}

/// La convocatoria del enlace personal, si ya se confirmó y los inmuebles por registrar.
#[utoipa::path(
    operation_id = "ver_recibo_convocatoria",
    get,
    path = "/recibo-convocatoria",
    tag = ETIQUETA_ASAMBLEAS,
    params(
        ("copropiedad_id" = Uuid, Path, description = "Copropiedad"),
        ("X-Recibo" = String, Header, description = "Token del enlace personal (correo o WhatsApp)"),
    ),
    responses(
        (status = OK, description = "Convocatoria del enlace", body = ReciboConvocatoriaRespuesta),
        (status = UNAUTHORIZED, description = "Token inválido (`no_autenticado`)", body = ErrorRespuesta),
        (status = TOO_MANY_REQUESTS, description = "Demasiadas peticiones desde esta IP (`demasiadas_peticiones`, cabecera `Retry-After`)", body = ErrorRespuesta),
    )
)]
pub async fn ver(
    _limite: LimitePublico,
    State(state): State<AppState>,
    r: ReciboConvocatoria,
) -> ApiResult<Json<ReciboConvocatoriaRespuesta>> {
    let v = uc::ver_recibo_convocatoria(&state.unidad, &RelojSistema, &r.ctx, &r.token).await?;
    Ok(Json(v.into()))
}

/// Confirma que la persona recibió la convocatoria. Idempotente: conserva la primera fecha.
#[utoipa::path(
    operation_id = "confirmar_recibo_convocatoria",
    post,
    path = "/recibo-convocatoria",
    tag = ETIQUETA_ASAMBLEAS,
    params(
        ("copropiedad_id" = Uuid, Path, description = "Copropiedad"),
        ("X-Recibo" = String, Header, description = "Token del enlace personal (correo o WhatsApp)"),
    ),
    responses(
        (status = OK, description = "Recibo confirmado", body = ReciboConvocatoriaRespuesta),
        (status = UNAUTHORIZED, description = "Token inválido (`no_autenticado`)", body = ErrorRespuesta),
        (status = TOO_MANY_REQUESTS, description = "Demasiadas peticiones desde esta IP (`demasiadas_peticiones`, cabecera `Retry-After`)", body = ErrorRespuesta),
    )
)]
pub async fn confirmar(
    _limite: LimitePublico,
    State(state): State<AppState>,
    r: ReciboConvocatoria,
) -> ApiResult<Json<ReciboConvocatoriaRespuesta>> {
    let v =
        uc::confirmar_recibo_convocatoria(&state.unidad, &RelojSistema, &r.ctx, &r.token).await?;
    Ok(Json(v.into()))
}
