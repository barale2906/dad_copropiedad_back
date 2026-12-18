//! Recibo de la convocatoria por correo (`/recibo-convocatoria`, sin sesión): el token del
//! enlace personal que trae el correo, en la cabecera `X-Recibo`, es la credencial. El correo
//! no tiene acuse de lectura; confirmar aquí es la prueba de que la persona la recibió.
//!
//! La web abre el enlace con `GET` (que no cambia nada, para que los escáneres de correo no
//! confirmen por la persona) y confirma con `POST` cuando la persona pulsa el botón.

use application::{
    casos_uso::asambleas::reuniones::{self as uc, ReciboDeConvocatoria},
    puertos::RelojSistema,
};
use axum::extract::State;
use chrono::{DateTime, Utc};
use domain::{Modalidad, TipoReunion};
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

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

/// Lo que ve la persona al abrir el enlace del correo.
#[derive(Debug, Serialize, ToSchema)]
pub struct ReciboConvocatoriaRespuesta {
    /// Copropiedad que convoca.
    pub copropiedad: String,
    pub titulo: String,
    #[schema(value_type = crate::esquemas::TipoReunion)]
    pub tipo: TipoReunion,
    #[schema(value_type = crate::esquemas::Modalidad)]
    pub modalidad: Modalidad,
    pub fecha_programada: DateTime<Utc>,
    pub lugar: Option<String>,
    /// Enlace de la reunión virtual, si la hay.
    pub enlace_video: Option<String>,
    /// Cuándo confirmó que recibió la convocatoria; `null` si todavía no.
    pub recibido_en: Option<DateTime<Utc>>,
}

impl From<ReciboDeConvocatoria> for ReciboConvocatoriaRespuesta {
    fn from(r: ReciboDeConvocatoria) -> Self {
        Self {
            copropiedad: r.copropiedad,
            titulo: r.reunion.titulo,
            tipo: r.reunion.tipo,
            modalidad: r.reunion.modalidad,
            fecha_programada: r.reunion.fecha_programada,
            lugar: r.reunion.lugar,
            enlace_video: r.reunion.enlace_video,
            recibido_en: r.recibido_en,
        }
    }
}

/// La convocatoria a la que corresponde el enlace del correo y si ya se confirmó.
#[utoipa::path(
    operation_id = "ver_recibo_convocatoria",
    get,
    path = "/recibo-convocatoria",
    tag = ETIQUETA_ASAMBLEAS,
    params(
        ("copropiedad_id" = Uuid, Path, description = "Copropiedad"),
        ("X-Recibo" = String, Header, description = "Token del enlace personal del correo"),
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
        ("X-Recibo" = String, Header, description = "Token del enlace personal del correo"),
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
