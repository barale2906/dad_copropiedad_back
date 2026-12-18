//! Rutas globales de la plataforma: `/api/v1/plataforma/…`.
//!
//! Operaciones que no pertenecen a una copropiedad: alta de copropiedades y de sus módulos
//! contratados, roles de plataforma, bloqueo de cuentas y revisión de reclamaciones de
//! organizaciones. Exigen permisos de
//! plataforma y, salvo que se desactive en desarrollo, una sesión con segundo factor.

use application::puertos::copropiedades::AltaCopropiedad;
use application::{
    casos_uso::{modulos, organizaciones as org, plataforma as uc},
    puertos::{RelojSistema, identidad::AsignacionPlataforma},
};
use axum::{extract::State, http::StatusCode};
use chrono::{DateTime, Utc};
use domain::{
    AsignacionRolId, CuentaId, EstadoCopropiedad, FormaCopropiedad, Modulo, Nit, ReclamacionId,
    RolId, TenantId, TipoCopropiedad,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};
use uuid::Uuid;

use crate::{
    error::{ApiResult, ErrorRespuesta},
    extractores::{Json, Path, Query},
    openapi::ETIQUETA_PLATAFORMA,
    routes::{
        organizaciones::ReclamacionRespuesta,
        roles::{FiltroAsignaciones, NuevoRolPeticion, PermisosPeticion, RolRespuesta},
    },
    sesion::OperadorPlataforma,
    state::AppState,
};

/// Router de la plataforma (se monta en `/api/v1/plataforma`).
pub fn rutas() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(listar_copropiedades, crear_copropiedad))
        .routes(routes!(cambiar_estado_copropiedad))
        .routes(routes!(habilitar_modulo))
        .routes(routes!(terminar_modulo))
        .routes(routes!(listar_roles, crear_rol))
        .routes(routes!(editar_permisos_rol))
        .routes(routes!(listar_asignaciones, asignar))
        .routes(routes!(revocar))
        .routes(routes!(bloquear_cuenta))
        .merge(super::usuarios::rutas_plataforma())
        .merge(super::plataforma_entidades::rutas())
        .routes(routes!(reclamaciones_pendientes))
        .routes(routes!(resolver_reclamacion))
        .merge(super::asambleas::lineas::rutas())
        .merge(super::directorio::rutas_plataforma())
        .merge(super::publicidad::rutas_plataforma())
        .merge(super::contabilidad::rutas_plataforma())
        .merge(super::cartera::rutas_plataforma())
        .merge(super::cobros::rutas_plataforma())
        .merge(super::nomina::rutas_plataforma())
}

/// Copropiedad registrada.
#[derive(Debug, Serialize, ToSchema)]
pub struct CopropiedadRespuesta {
    pub id: Uuid,
    pub nombre: String,
}

/// Todas las copropiedades de la plataforma.
#[utoipa::path(
    get,
    path = "/copropiedades",
    tag = ETIQUETA_PLATAFORMA,
    security(("bearer" = [])),
    responses(
        (status = OK, description = "Copropiedades", body = Vec<CopropiedadRespuesta>),
        (status = FORBIDDEN, description = "Sin `plataforma.copropiedades.ver` (`sin_permiso`) o sin segundo factor (`segundo_factor_requerido`)", body = ErrorRespuesta),
    )
)]
pub async fn listar_copropiedades(
    State(state): State<AppState>,
    OperadorPlataforma(op): OperadorPlataforma,
) -> ApiResult<Json<Vec<CopropiedadRespuesta>>> {
    let lista = uc::listar_copropiedades(&state.plataforma, &op.ctx).await?;
    Ok(Json(
        lista
            .into_iter()
            .map(|c| CopropiedadRespuesta {
                id: c.id.as_uuid(),
                nombre: c.nombre,
            })
            .collect(),
    ))
}

/// Alta de una copropiedad.
#[derive(Debug, Deserialize, ToSchema)]
pub struct NuevaCopropiedadPeticion {
    #[schema(example = "Conjunto Residencial Alameda")]
    pub nombre: String,
    /// Cuenta existente que será su primer administrador (o `administrador`, no los dos).
    pub administrador_cuenta_id: Option<Uuid>,
    /// Administrador nuevo: se crea su cuenta (o se usa la de ese correo) y recibe el código
    /// para definir su contraseña.
    pub administrador: Option<crate::routes::usuarios::AdministradorNuevoPeticion>,
    /// NIT con o sin dígito de verificación (se valida con el algoritmo de la DIAN).
    #[schema(value_type = Option<String>, example = "900123456-8")]
    pub nit: Option<Nit>,
    /// `residencial` (por defecto), `comercial` o `mixta`.
    #[schema(value_type = Option<crate::esquemas::TipoCopropiedad>)]
    pub tipo: Option<TipoCopropiedad>,
    /// `conjunto` (por defecto), `edificio`, `condominio`, `centro_comercial`, `parcelacion`
    /// u `otro`.
    #[schema(value_type = Option<crate::esquemas::FormaCopropiedad>)]
    pub forma: Option<FormaCopropiedad>,
}

/// Da de alta una copropiedad (en configuración) y le asigna su primer administrador.
#[utoipa::path(
    post,
    path = "/copropiedades",
    tag = ETIQUETA_PLATAFORMA,
    security(("bearer" = [])),
    request_body = NuevaCopropiedadPeticion,
    responses(
        (status = CREATED, description = "Copropiedad creada", body = CopropiedadRespuesta),
        (status = FORBIDDEN, description = "Sin `plataforma.copropiedades.crear`", body = ErrorRespuesta),
        (status = NOT_FOUND, description = "La cuenta del administrador no existe", body = ErrorRespuesta),
        (status = CONFLICT, description = "Otra copropiedad tiene ese NIT, o el `usuario` del administrador nuevo es de otra cuenta o la de su correo está bloqueada (`conflicto`)", body = ErrorRespuesta),
        (status = UNPROCESSABLE_ENTITY, description = "Falta el administrador o vienen los dos, o datos inválidos (`validacion`)", body = ErrorRespuesta),
    )
)]
pub async fn crear_copropiedad(
    State(state): State<AppState>,
    OperadorPlataforma(op): OperadorPlataforma,
    Json(p): Json<NuevaCopropiedadPeticion>,
) -> ApiResult<(StatusCode, Json<CopropiedadRespuesta>)> {
    let administrador =
        crate::routes::usuarios::administrador_alta(p.administrador_cuenta_id, p.administrador)?;
    let id = uc::crear_copropiedad(
        &state.plataforma,
        &state.unidad,
        &RelojSistema,
        &op.ctx,
        AltaCopropiedad {
            nombre: p.nombre.clone(),
            nit: p.nit,
            tipo: p.tipo.unwrap_or(TipoCopropiedad::Residencial),
            forma: p.forma.unwrap_or(FormaCopropiedad::Conjunto),
        },
        administrador,
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(CopropiedadRespuesta {
            id: id.as_uuid(),
            nombre: p.nombre.trim().to_owned(),
        }),
    ))
}

/// Estado nuevo de una copropiedad.
#[derive(Debug, Deserialize, ToSchema)]
pub struct EstadoCopropiedadPeticion {
    /// `activa`, `suspendida` o `retirada` (desde `en_configuracion` solo `activa` o `retirada`).
    #[schema(value_type = crate::esquemas::EstadoCopropiedad)]
    pub estado: EstadoCopropiedad,
}

/// Estado resultante.
#[derive(Debug, Serialize, ToSchema)]
pub struct EstadoCopropiedadRespuesta {
    #[schema(value_type = crate::esquemas::EstadoCopropiedad)]
    pub estado: EstadoCopropiedad,
}

/// Activa, suspende, reactiva o retira una copropiedad (alias de
/// `POST /plataforma/entidades/{entidad_id}/estado`).
#[utoipa::path(
    post,
    path = "/copropiedades/{copropiedad_id}/estado",
    tag = ETIQUETA_PLATAFORMA,
    security(("bearer" = [])),
    params(("copropiedad_id" = Uuid, Path, description = "Copropiedad")),
    request_body = EstadoCopropiedadPeticion,
    responses(
        (status = OK, description = "Estado cambiado", body = EstadoCopropiedadRespuesta),
        (status = FORBIDDEN, description = "Sin `plataforma.copropiedades.crear`", body = ErrorRespuesta),
        (status = NOT_FOUND, description = "No existe", body = ErrorRespuesta),
        (status = CONFLICT, description = "Transición no permitida (`conflicto_estado`)", body = ErrorRespuesta),
    )
)]
pub async fn cambiar_estado_copropiedad(
    State(state): State<AppState>,
    OperadorPlataforma(op): OperadorPlataforma,
    Path(copropiedad_id): Path<Uuid>,
    Json(p): Json<EstadoCopropiedadPeticion>,
) -> ApiResult<Json<EstadoCopropiedadRespuesta>> {
    let estado = uc::cambiar_estado_entidad(
        &state.plataforma,
        &state.unidad,
        &RelojSistema,
        &op.ctx,
        TenantId::from_uuid(copropiedad_id),
        p.estado,
    )
    .await?;
    Ok(Json(EstadoCopropiedadRespuesta { estado }))
}

/// Contrato de un módulo para una copropiedad.
#[derive(Debug, Deserialize, ToSchema)]
pub struct HabilitarModuloPeticion {
    #[schema(value_type = crate::esquemas::Modulo)]
    pub modulo: String,
    /// Desde cuándo (por defecto, ahora).
    pub desde: Option<DateTime<Utc>>,
    /// Hasta cuándo, excluido (por defecto, sin fin).
    pub hasta: Option<DateTime<Utc>>,
}

/// Periodo contratado de un módulo.
#[derive(Debug, Serialize, ToSchema)]
pub struct PeriodoModuloRespuesta {
    #[schema(value_type = crate::esquemas::Modulo)]
    pub modulo: Modulo,
    pub desde: DateTime<Utc>,
    pub hasta: Option<DateTime<Utc>>,
    /// Línea de cobro que se agregó a la suscripción de la entidad (si tiene suscripción y hay un
    /// producto con tarifa para el módulo); `null` si no: el módulo queda en
    /// `modulos_sin_cobro`.
    pub linea_suscripcion_id: Option<Uuid>,
}

/// Habilita un módulo en una copropiedad (venta por módulo). Los endpoints del módulo dejan de
/// responder `modulo_no_habilitado` desde `desde`. Si la entidad tiene suscripción y hay un
/// producto con tarifa para el módulo, agrega su línea de cobro.
#[utoipa::path(
    post,
    path = "/copropiedades/{copropiedad_id}/modulos",
    tag = ETIQUETA_PLATAFORMA,
    security(("bearer" = [])),
    params(("copropiedad_id" = Uuid, Path, description = "Copropiedad")),
    request_body = HabilitarModuloPeticion,
    responses(
        (status = CREATED, description = "Periodo registrado", body = PeriodoModuloRespuesta),
        (status = FORBIDDEN, description = "Sin `plataforma.modulos.gestionar`", body = ErrorRespuesta),
        (status = NOT_FOUND, description = "La copropiedad no existe", body = ErrorRespuesta),
        (status = UNPROCESSABLE_ENTITY, description = "Módulo desconocido o `hasta` no posterior a `desde` (`validacion`)", body = ErrorRespuesta),
    )
)]
pub async fn habilitar_modulo(
    State(state): State<AppState>,
    OperadorPlataforma(op): OperadorPlataforma,
    Path(copropiedad_id): Path<Uuid>,
    Json(p): Json<HabilitarModuloPeticion>,
) -> ApiResult<(StatusCode, Json<PeriodoModuloRespuesta>)> {
    let (periodo, linea) = application::casos_uso::cobros::habilitar_modulo_con_cobro(
        &state.unidad,
        &state.plataforma,
        &RelojSistema,
        &op.ctx,
        TenantId::from_uuid(copropiedad_id),
        Modulo::try_from(p.modulo.as_str())?,
        p.desde,
        p.hasta,
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(PeriodoModuloRespuesta {
            modulo: periodo.modulo,
            desde: periodo.desde,
            hasta: periodo.hasta,
            linea_suscripcion_id: linea.map(|l| l.id.as_uuid()),
        }),
    ))
}

/// Periodos cerrados al terminar un módulo.
#[derive(Debug, Serialize, ToSchema)]
pub struct ModuloTerminadoRespuesta {
    /// Cuántos periodos abiertos se cerraron (0 si el módulo no estaba habilitado).
    pub terminados: u64,
}

/// Termina un módulo en una copropiedad desde ahora; el historial de periodos se conserva.
/// El de asambleas no termina con una reunión convocada, en registro, instalada o suspendida.
#[utoipa::path(
    delete,
    path = "/copropiedades/{copropiedad_id}/modulos/{modulo}",
    tag = ETIQUETA_PLATAFORMA,
    security(("bearer" = [])),
    params(
        ("copropiedad_id" = Uuid, Path, description = "Copropiedad"),
        ("modulo" = crate::esquemas::Modulo, Path, description = "Módulo"),
    ),
    responses(
        (status = OK, description = "Módulo terminado", body = ModuloTerminadoRespuesta),
        (status = FORBIDDEN, description = "Sin `plataforma.modulos.gestionar`", body = ErrorRespuesta),
        (status = CONFLICT, description = "Asambleas con una reunión programada o en curso: se cierra o cancela antes (`conflicto`)", body = ErrorRespuesta),
        (status = UNPROCESSABLE_ENTITY, description = "Módulo desconocido (`validacion`)", body = ErrorRespuesta),
    )
)]
pub async fn terminar_modulo(
    State(state): State<AppState>,
    OperadorPlataforma(op): OperadorPlataforma,
    Path((copropiedad_id, modulo)): Path<(Uuid, String)>,
) -> ApiResult<Json<ModuloTerminadoRespuesta>> {
    let terminados = modulos::terminar_modulo(
        &state.unidad,
        &RelojSistema,
        &op.ctx,
        TenantId::from_uuid(copropiedad_id),
        Modulo::try_from(modulo.as_str())?,
    )
    .await?;
    Ok(Json(ModuloTerminadoRespuesta { terminados }))
}

/// Roles de plataforma (plantillas y propios).
#[utoipa::path(
    get,
    path = "/roles",
    tag = ETIQUETA_PLATAFORMA,
    security(("bearer" = [])),
    responses(
        (status = OK, description = "Roles de plataforma", body = Vec<RolRespuesta>),
        (status = FORBIDDEN, description = "Sin `plataforma.roles.asignar` ni `plataforma.roles.gestionar` (`sin_permiso`) o sin segundo factor (`segundo_factor_requerido`)", body = ErrorRespuesta),
    )
)]
pub async fn listar_roles(
    State(state): State<AppState>,
    OperadorPlataforma(op): OperadorPlataforma,
) -> ApiResult<Json<Vec<RolRespuesta>>> {
    let roles = uc::listar_roles_plataforma(&state.plataforma, &op.ctx).await?;
    Ok(Json(roles.into_iter().map(Into::into).collect()))
}

/// Crea un rol de plataforma propio (solo permisos de plataforma).
#[utoipa::path(
    post,
    path = "/roles",
    tag = ETIQUETA_PLATAFORMA,
    security(("bearer" = [])),
    request_body = NuevoRolPeticion,
    responses(
        (status = CREATED, description = "Rol creado", body = RolRespuesta),
        (status = CONFLICT, description = "Código repetido", body = ErrorRespuesta),
        (status = FORBIDDEN, description = "Sin `plataforma.roles.gestionar` (`sin_permiso`) o sin segundo factor (`segundo_factor_requerido`)", body = ErrorRespuesta),
    )
)]
pub async fn crear_rol(
    State(state): State<AppState>,
    OperadorPlataforma(op): OperadorPlataforma,
    Json(p): Json<NuevoRolPeticion>,
) -> ApiResult<(StatusCode, Json<RolRespuesta>)> {
    let rol = uc::crear_rol_plataforma(&state.plataforma, &op.ctx, p.into()).await?;
    Ok((StatusCode::CREATED, Json(rol.into())))
}

/// Reemplaza los permisos de un rol de plataforma propio.
#[utoipa::path(
    put,
    path = "/roles/{rol_id}/permisos",
    tag = ETIQUETA_PLATAFORMA,
    security(("bearer" = [])),
    params(("rol_id" = Uuid, Path, description = "Rol")),
    request_body = PermisosPeticion,
    responses(
        (status = OK, description = "Rol actualizado", body = RolRespuesta),
        (status = FORBIDDEN, description = "Sin `plataforma.roles.gestionar` (`sin_permiso`) o sin segundo factor (`segundo_factor_requerido`)", body = ErrorRespuesta),
    )
)]
pub async fn editar_permisos_rol(
    State(state): State<AppState>,
    OperadorPlataforma(op): OperadorPlataforma,
    Path(rol_id): Path<Uuid>,
    Json(p): Json<PermisosPeticion>,
) -> ApiResult<Json<RolRespuesta>> {
    let rol = uc::editar_permisos_rol_plataforma(
        &state.plataforma,
        &op.ctx,
        RolId::from_uuid(rol_id),
        p.conjunto(),
    )
    .await?;
    Ok(Json(rol.into()))
}

/// Asignación de un rol de plataforma.
#[derive(Debug, Deserialize, ToSchema)]
pub struct AsignacionPlataformaPeticion {
    pub cuenta_id: Uuid,
    pub rol_id: Uuid,
}

/// Asignación creada.
#[derive(Debug, Serialize, ToSchema)]
pub struct AsignacionPlataformaRespuesta {
    pub id: Uuid,
}

/// Asignación de un rol de plataforma (vigente o histórica).
#[derive(Debug, Serialize, ToSchema)]
pub struct AsignacionPlataformaDetalleRespuesta {
    /// Lo que se pasa a `DELETE /plataforma/asignaciones/{asignacion_id}`.
    pub id: Uuid,
    pub cuenta_id: Uuid,
    pub rol_id: Uuid,
    pub vigente_desde: DateTime<Utc>,
    /// `null` = vigente sin fecha de fin.
    pub vigente_hasta: Option<DateTime<Utc>>,
    pub asignado_por: Option<Uuid>,
}

impl From<AsignacionPlataforma> for AsignacionPlataformaDetalleRespuesta {
    fn from(a: AsignacionPlataforma) -> Self {
        Self {
            id: a.id.as_uuid(),
            cuenta_id: a.cuenta_id.as_uuid(),
            rol_id: a.rol_id.as_uuid(),
            vigente_desde: a.vigente_desde,
            vigente_hasta: a.vigente_hasta,
            asignado_por: a.asignado_por.map(CuentaId::as_uuid),
        }
    }
}

/// Historial de asignaciones de roles de plataforma, las más recientes primero.
#[utoipa::path(
    get,
    path = "/asignaciones",
    tag = ETIQUETA_PLATAFORMA,
    security(("bearer" = [])),
    params(FiltroAsignaciones),
    responses(
        (status = OK, description = "Asignaciones", body = Vec<AsignacionPlataformaDetalleRespuesta>),
        (status = FORBIDDEN, description = "Sin `plataforma.roles.asignar` ni `plataforma.roles.gestionar` (`sin_permiso`) o sin segundo factor (`segundo_factor_requerido`)", body = ErrorRespuesta),
    )
)]
pub async fn listar_asignaciones(
    State(state): State<AppState>,
    OperadorPlataforma(op): OperadorPlataforma,
    Query(f): Query<FiltroAsignaciones>,
) -> ApiResult<Json<Vec<AsignacionPlataformaDetalleRespuesta>>> {
    let lista = uc::listar_asignaciones_plataforma(
        &state.plataforma,
        &op.ctx,
        f.cuenta_id.map(CuentaId::from_uuid),
    )
    .await?;
    Ok(Json(lista.into_iter().map(Into::into).collect()))
}

/// Asigna un rol de plataforma (soporte, comercial, superusuario…).
#[utoipa::path(
    post,
    path = "/asignaciones",
    tag = ETIQUETA_PLATAFORMA,
    security(("bearer" = [])),
    request_body = AsignacionPlataformaPeticion,
    responses(
        (status = CREATED, description = "Asignado", body = AsignacionPlataformaRespuesta),
        (status = FORBIDDEN, description = "Sin `plataforma.roles.asignar` (`sin_permiso`) o sin segundo factor (`segundo_factor_requerido`)", body = ErrorRespuesta),
    )
)]
pub async fn asignar(
    State(state): State<AppState>,
    OperadorPlataforma(op): OperadorPlataforma,
    Json(p): Json<AsignacionPlataformaPeticion>,
) -> ApiResult<(StatusCode, Json<AsignacionPlataformaRespuesta>)> {
    let a = uc::asignar_rol_plataforma(
        &state.plataforma,
        &RelojSistema,
        &op.ctx,
        CuentaId::from_uuid(p.cuenta_id),
        RolId::from_uuid(p.rol_id),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(AsignacionPlataformaRespuesta { id: a.id.as_uuid() }),
    ))
}

/// Termina una asignación de plataforma (nunca el último superusuario).
#[utoipa::path(
    delete,
    path = "/asignaciones/{asignacion_id}",
    tag = ETIQUETA_PLATAFORMA,
    security(("bearer" = [])),
    params(("asignacion_id" = Uuid, Path, description = "Asignación")),
    responses(
        (status = NO_CONTENT, description = "Terminada"),
        (status = CONFLICT, description = "Último superusuario", body = ErrorRespuesta),
        (status = FORBIDDEN, description = "Sin `plataforma.roles.asignar` (`sin_permiso`) o sin segundo factor (`segundo_factor_requerido`)", body = ErrorRespuesta),
    )
)]
pub async fn revocar(
    State(state): State<AppState>,
    OperadorPlataforma(op): OperadorPlataforma,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    uc::revocar_rol_plataforma(
        &state.plataforma,
        &RelojSistema,
        &op.ctx,
        AsignacionRolId::from_uuid(id),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Bloquea una cuenta y cierra sus sesiones.
#[utoipa::path(
    post,
    path = "/cuentas/{cuenta_id}/bloquear",
    tag = ETIQUETA_PLATAFORMA,
    security(("bearer" = [])),
    params(("cuenta_id" = Uuid, Path, description = "Cuenta")),
    responses(
        (status = NO_CONTENT, description = "Bloqueada"),
        (status = FORBIDDEN, description = "Sin `plataforma.cuentas.bloquear` (`sin_permiso`) o sin segundo factor (`segundo_factor_requerido`)", body = ErrorRespuesta),
    )
)]
pub async fn bloquear_cuenta(
    State(state): State<AppState>,
    OperadorPlataforma(op): OperadorPlataforma,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    uc::bloquear_cuenta(
        &state.plataforma,
        &RelojSistema,
        &op.ctx,
        CuentaId::from_uuid(id),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Reclamaciones de organizaciones pendientes de revisión.
#[utoipa::path(
    get,
    path = "/reclamaciones",
    tag = ETIQUETA_PLATAFORMA,
    security(("bearer" = [])),
    responses(
        (status = OK, description = "Pendientes", body = Vec<ReclamacionRespuesta>),
        (status = FORBIDDEN, description = "Sin `plataforma.organizaciones.revisar` (`sin_permiso`) o sin segundo factor (`segundo_factor_requerido`)", body = ErrorRespuesta),
    )
)]
pub async fn reclamaciones_pendientes(
    State(state): State<AppState>,
    OperadorPlataforma(op): OperadorPlataforma,
) -> ApiResult<Json<Vec<ReclamacionRespuesta>>> {
    let lista = org::reclamaciones_pendientes(&state.plataforma, &op.ctx).await?;
    Ok(Json(lista.into_iter().map(Into::into).collect()))
}

/// Decisión sobre una reclamación.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ResolucionPeticion {
    pub aprobar: bool,
    pub motivo: Option<String>,
}

/// Aprueba (la cuenta queda como dueña de la ficha) o rechaza una reclamación.
#[utoipa::path(
    post,
    path = "/reclamaciones/{reclamacion_id}/resolver",
    tag = ETIQUETA_PLATAFORMA,
    security(("bearer" = [])),
    params(("reclamacion_id" = Uuid, Path, description = "Reclamación")),
    request_body = ResolucionPeticion,
    responses(
        (status = NO_CONTENT, description = "Resuelta"),
        (status = CONFLICT, description = "Ya estaba resuelta", body = ErrorRespuesta),
        (status = FORBIDDEN, description = "Sin `plataforma.organizaciones.revisar` (`sin_permiso`) o sin segundo factor (`segundo_factor_requerido`)", body = ErrorRespuesta),
    )
)]
pub async fn resolver_reclamacion(
    State(state): State<AppState>,
    OperadorPlataforma(op): OperadorPlataforma,
    Path(id): Path<Uuid>,
    Json(p): Json<ResolucionPeticion>,
) -> ApiResult<StatusCode> {
    org::resolver_reclamacion(
        &state.plataforma,
        &RelojSistema,
        &op.ctx,
        ReclamacionId::from_uuid(id),
        p.aprobar,
        p.motivo.as_deref(),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
