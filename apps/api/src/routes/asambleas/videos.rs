//! Videos de la proyección: cortos y propios, en bucle en la pantalla de la sala mientras la gente
//! se registra. Un archivo MP4 o WebM guardado en el servidor o una URL que la entidad define.

use application::{
    casos_uso::asambleas::videos::{self as uc, VideoConEnlace},
    puertos::{RelojSistema, asambleas::OrigenVideo},
};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::StatusCode,
};
use domain::{NombreArchivo, ReunionId, TipoArchivo, VideoReunionId};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};
use uuid::Uuid;

use crate::{
    error::{ApiResult, ErrorRespuesta},
    extractores::{Json, Path, Query},
    openapi::ETIQUETA_ASAMBLEAS,
    sesion::EnCopropiedad,
    state::AppState,
};

pub fn rutas() -> OpenApiRouter<AppState> {
    // Solo la subida admite el tamaño de un archivo; el resto de la API, mucho menos.
    let limite = usize::try_from(TipoArchivo::TAMANO_MAXIMO_VIDEO)
        .unwrap_or(usize::MAX)
        .saturating_add(1024);
    OpenApiRouter::new()
        .routes(routes!(subir))
        .layer(DefaultBodyLimit::max(limite))
        .routes(routes!(listar))
        .routes(routes!(agregar_url))
        .routes(routes!(quitar))
}

/// Video de la lista de reproducción.
#[derive(Debug, Serialize, ToSchema)]
pub struct VideoRespuesta {
    pub id: Uuid,
    /// Posición en la lista (desde 1).
    pub orden: u16,
    pub titulo: String,
    /// `archivo` (guardado en el servidor) o `url` (definida por la entidad).
    pub origen: String,
    /// Desde dónde se reproduce: la URL definida o el enlace firmado del archivo (vence en una
    /// hora; la pantalla lo descarga completo al abrirse).
    pub url: String,
    /// Tamaño del archivo del servidor; `null` en un video por URL.
    pub tamano_bytes: Option<u64>,
}

impl From<VideoConEnlace> for VideoRespuesta {
    fn from(v: VideoConEnlace) -> Self {
        Self {
            id: v.video.id.as_uuid(),
            orden: v.video.orden,
            titulo: v.video.titulo,
            origen: match v.video.origen {
                OrigenVideo::Archivo(_) => "archivo".into(),
                OrigenVideo::Url(_) => "url".into(),
            },
            url: v.url,
            tamano_bytes: v.tamano_bytes,
        }
    }
}

/// Videos de la proyección, en el orden de reproducción.
#[utoipa::path(
    operation_id = "listar_videos_proyeccion",
    get,
    path = "/asambleas/{reunion_id}/videos",
    tag = ETIQUETA_ASAMBLEAS,
    security(("bearer" = [])),
    params(("copropiedad_id" = Uuid, Path, description = "Copropiedad"), ("reunion_id" = Uuid, Path, description = "Reunión")),
    responses(
        (status = OK, description = "Videos", body = Vec<VideoRespuesta>),
        (status = FORBIDDEN, description = "Sin `asambleas.ver` (`sin_permiso`) o módulo no contratado (`modulo_no_habilitado`)", body = ErrorRespuesta),
    )
)]
pub async fn listar(
    State(state): State<AppState>,
    en: EnCopropiedad,
    Path(ruta): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<VideoRespuesta>>> {
    let v = uc::listar_videos(
        &state.unidad,
        state.archivos.as_ref(),
        &RelojSistema,
        &en.ctx,
        ReunionId::from_uuid(ruta.1),
    )
    .await?;
    Ok(Json(v.into_iter().map(Into::into).collect()))
}

/// Datos del video que se sube (el contenido va en el cuerpo, tal cual).
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DatosVideo {
    /// Título para la lista.
    #[param(example = "Bienvenida a la asamblea")]
    pub titulo: String,
    /// Nombre original del archivo.
    #[param(example = "bienvenida.mp4")]
    pub nombre: String,
}

/// Sube un video MP4 o WebM al servidor (hasta 24 MB) y lo agrega al final de la lista. El tipo
/// se verifica por el contenido.
#[utoipa::path(
    operation_id = "subir_video_proyeccion",
    post,
    path = "/asambleas/{reunion_id}/videos",
    tag = ETIQUETA_ASAMBLEAS,
    security(("bearer" = [])),
    params(("copropiedad_id" = Uuid, Path, description = "Copropiedad"), ("reunion_id" = Uuid, Path, description = "Reunión"), DatosVideo),
    request_body(content = Vec<u8>, content_type = "application/octet-stream",
                 description = "Contenido del video"),
    responses(
        (status = CREATED, description = "Video agregado", body = VideoRespuesta),
        (status = CONFLICT, description = "La asamblea ya terminó o la lista está llena (`conflicto`)", body = ErrorRespuesta),
        (status = UNPROCESSABLE_ENTITY, description = "No es MP4 ni WebM, está vacío o es muy grande (`validacion`)", body = ErrorRespuesta),
        (status = FORBIDDEN, description = "Sin `asambleas.convocar` (`sin_permiso`) o módulo no contratado (`modulo_no_habilitado`)", body = ErrorRespuesta),
    )
)]
pub async fn subir(
    State(state): State<AppState>,
    en: EnCopropiedad,
    Path(ruta): Path<(Uuid, Uuid)>,
    Query(d): Query<DatosVideo>,
    cuerpo: Bytes,
) -> ApiResult<(StatusCode, Json<VideoRespuesta>)> {
    let v = uc::subir_video(
        &state.unidad,
        state.archivos.as_ref(),
        &RelojSistema,
        &en.ctx,
        ReunionId::from_uuid(ruta.1),
        uc::VideoSubido {
            titulo: d.titulo,
            nombre_original: NombreArchivo::new(&d.nombre)?,
            contenido: cuerpo.to_vec(),
        },
    )
    .await?;
    // La respuesta trae el enlace de reproducción como la lista: se vuelve a leer ya guardado.
    let reunion = ReunionId::from_uuid(ruta.1);
    let respuesta = uc::listar_videos(
        &state.unidad,
        state.archivos.as_ref(),
        &RelojSistema,
        &en.ctx,
        reunion,
    )
    .await?
    .into_iter()
    .find(|x| x.video.id == v.id)
    .map(VideoRespuesta::from)
    .ok_or(application::AppError::NoEncontrado("video"))?;
    Ok((StatusCode::CREATED, Json(respuesta)))
}

/// Video definido por URL.
#[derive(Debug, Deserialize, ToSchema)]
pub struct VideoUrlPeticion {
    #[schema(example = "Cómo votar desde el celular")]
    pub titulo: String,
    /// `http` o `https`, sin usuario ni contraseña, de hasta 500 caracteres.
    #[schema(example = "https://medios.mi-ph.co/como-votar.mp4")]
    pub url: String,
}

/// Agrega al final de la lista un video que está en una URL definida (p. ej. de su propio
/// servidor). No se admiten servicios de terceros incrustados: la pantalla lo reproduce con su
/// propio reproductor.
#[utoipa::path(
    operation_id = "agregar_video_proyeccion_url",
    post,
    path = "/asambleas/{reunion_id}/videos/url",
    tag = ETIQUETA_ASAMBLEAS,
    security(("bearer" = [])),
    params(("copropiedad_id" = Uuid, Path, description = "Copropiedad"), ("reunion_id" = Uuid, Path, description = "Reunión")),
    request_body = VideoUrlPeticion,
    responses(
        (status = CREATED, description = "Video agregado", body = VideoRespuesta),
        (status = CONFLICT, description = "La asamblea ya terminó o la lista está llena (`conflicto`)", body = ErrorRespuesta),
        (status = UNPROCESSABLE_ENTITY, description = "URL no válida (`validacion`)", body = ErrorRespuesta),
        (status = FORBIDDEN, description = "Sin `asambleas.convocar` (`sin_permiso`) o módulo no contratado (`modulo_no_habilitado`)", body = ErrorRespuesta),
    )
)]
pub async fn agregar_url(
    State(state): State<AppState>,
    en: EnCopropiedad,
    Path(ruta): Path<(Uuid, Uuid)>,
    Json(p): Json<VideoUrlPeticion>,
) -> ApiResult<(StatusCode, Json<VideoRespuesta>)> {
    let v = uc::agregar_video_url(
        &state.unidad,
        &RelojSistema,
        &en.ctx,
        ReunionId::from_uuid(ruta.1),
        &p.titulo,
        &p.url,
    )
    .await?;
    let url = match v.origen {
        OrigenVideo::Url(u) => u,
        OrigenVideo::Archivo(_) => String::new(),
    };
    Ok((
        StatusCode::CREATED,
        Json(VideoRespuesta {
            id: v.id.as_uuid(),
            orden: v.orden,
            titulo: v.titulo,
            origen: "url".into(),
            url,
            tamano_bytes: None,
        }),
    ))
}

/// Quita un video de la lista.
#[utoipa::path(
    operation_id = "quitar_video_proyeccion",
    delete,
    path = "/asambleas/{reunion_id}/videos/{video_id}",
    tag = ETIQUETA_ASAMBLEAS,
    security(("bearer" = [])),
    params(("copropiedad_id" = Uuid, Path, description = "Copropiedad"), ("reunion_id" = Uuid, Path, description = "Reunión"), ("video_id" = Uuid, Path, description = "Video")),
    responses(
        (status = NO_CONTENT, description = "Quitado"),
        (status = NOT_FOUND, description = "No existe (`no_encontrado`)", body = ErrorRespuesta),
        (status = FORBIDDEN, description = "Sin `asambleas.convocar` (`sin_permiso`) o módulo no contratado (`modulo_no_habilitado`)", body = ErrorRespuesta),
    )
)]
pub async fn quitar(
    State(state): State<AppState>,
    en: EnCopropiedad,
    Path(ruta): Path<(Uuid, Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    uc::quitar_video(
        &state.unidad,
        &RelojSistema,
        &en.ctx,
        ReunionId::from_uuid(ruta.1),
        VideoReunionId::from_uuid(ruta.2),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
