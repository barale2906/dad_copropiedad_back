//! Videos de la proyección: cortos y propios, se reproducen en bucle en la pantalla de la sala
//! mientras la gente se registra.
//!
//! Un video es un archivo MP4 o WebM guardado en el servidor (el almacén de la entidad) o una URL
//! `http(s)` que la entidad define (p. ej. de su propio servidor); nunca un servicio de
//! terceros incrustado. Prepararlos exige `asambleas.convocar`; verlos (la proyección),
//! `asambleas.ver`.

use std::time::Duration;

use domain::{
    EstadoReunion, MAX_VIDEOS_PROYECCION, NombreArchivo, Permiso, ReunionId, TipoArchivo,
    VideoReunionId, validar_url_video,
};

use super::{ACCION_VIDEO, TxAsambleas, abrir, reunion_de, texto};
use crate::{
    AppError, AppResult, Contexto,
    auditoria::{DetalleAuditoria, EventoAuditoria},
    casos_uso::archivos::{ArchivoSubido, borrar_huerfano, nuevo_archivo, registrar_en},
    puertos::{
        AlmacenArchivos, RegistroAuditoria, Reloj, RepositorioArchivos, RepositorioAsambleas,
        Transaccion, UnidadDeTrabajo,
        archivos::DescargaArchivo,
        asambleas::{OrigenVideo, VideoReunion},
    },
};

/// Vigencia del enlace de un video del servidor: la pantalla lo descarga completo al abrirse y lo
/// repite desde la memoria, así que basta con un rato corto.
pub const VIGENCIA_ENLACE_VIDEO: Duration = Duration::from_secs(60 * 60);

/// Video que llega para guardarse en el servidor.
#[derive(Debug, Clone)]
pub struct VideoSubido {
    /// Título para la lista de reproducción.
    pub titulo: String,
    pub nombre_original: NombreArchivo,
    pub contenido: Vec<u8>,
}

/// Un video con la dirección desde la que se reproduce.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoConEnlace {
    pub video: VideoReunion,
    /// URL de reproducción: la definida, o el enlace firmado del archivo (vence en
    /// [`VIGENCIA_ENLACE_VIDEO`]).
    pub url: String,
    /// Tamaño del archivo del servidor; `None` en un video por URL.
    pub tamano_bytes: Option<u64>,
}

/// Puertos de la transacción que usan los videos.
pub trait TxVideos: TxAsambleas + RepositorioArchivos {}

impl<T: TxAsambleas + RepositorioArchivos> TxVideos for T {}

/// Videos de la reunión, en el orden de reproducción, con su dirección.
///
/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.ver`; [`AppError::NoEncontrado`].
pub async fn listar_videos<U, A>(
    unidad: &U,
    almacen: &A,
    reloj: &impl Reloj,
    ctx: &Contexto,
    reunion: ReunionId,
) -> AppResult<Vec<VideoConEnlace>>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxVideos,
    A: AlmacenArchivos,
{
    ctx.exigir(Permiso::AsambleasVer)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    reunion_de(&mut tx, reunion).await?;
    let ahora = reloj.ahora();
    let vigencia = chrono::Duration::from_std(VIGENCIA_ENLACE_VIDEO).map_err(AppError::infra)?;
    let mut salida = Vec::new();
    for video in tx.videos(reunion).await? {
        let (url, tamano_bytes) = match &video.origen {
            OrigenVideo::Url(u) => (u.clone(), None),
            OrigenVideo::Archivo(id) => {
                let archivo = tx
                    .buscar(*id)
                    .await?
                    .ok_or(AppError::NoEncontrado("archivo del video"))?;
                let url = almacen.url_temporal(&DescargaArchivo {
                    clave: archivo.clave,
                    tipo: archivo.tipo,
                    nombre: archivo.nombre_original,
                    vence_en: ahora + vigencia,
                })?;
                (url, Some(archivo.tamano_bytes))
            }
        };
        salida.push(VideoConEnlace {
            video,
            url,
            tamano_bytes,
        });
    }
    Ok(salida)
}

/// Sube un video MP4 o WebM al servidor y lo agrega al final de la lista.
///
/// Los bytes se guardan **antes** de la transacción final y se borran si esta falla (como
/// `subir_archivo`).
///
/// # Errors
///
/// - [`AppError::SinPermiso`] sin `asambleas.convocar`; [`AppError::NoEncontrado`].
/// - [`AppError::Dominio`] si el contenido está vacío, no es MP4/WebM o pasa del máximo.
/// - [`AppError::Conflicto`] si la reunión ya terminó o la lista está llena.
pub async fn subir_video<U, A>(
    unidad: &U,
    almacen: &A,
    reloj: &impl Reloj,
    ctx: &Contexto,
    reunion: ReunionId,
    subido: VideoSubido,
) -> AppResult<VideoReunion>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxVideos,
    A: AlmacenArchivos,
{
    ctx.exigir(Permiso::AsambleasConvocar)?;
    let titulo = texto("titulo", &subido.titulo, 200)?;
    let tipo = TipoArchivo::validar_video(&subido.contenido)?;
    // Se verifica antes de guardar los bytes para no dejar un archivo huérfano por una lista llena.
    {
        let mut tx = abrir(unidad, reloj, ctx).await?;
        siguiente_orden(&mut tx, reunion).await?;
    }
    let subido = ArchivoSubido {
        nombre_original: subido.nombre_original,
        clasificacion: domain::ClasificacionArchivo::Interno,
        contenido: subido.contenido,
    };
    let archivo = nuevo_archivo(ctx, almacen, reloj, &subido, tipo);
    almacen.guardar(&archivo.clave, &subido.contenido).await?;
    let resultado = async {
        let mut tx = abrir(unidad, reloj, ctx).await?;
        let orden = siguiente_orden(&mut tx, reunion).await?;
        registrar_en(&mut tx, &archivo).await?;
        let video = VideoReunion {
            id: VideoReunionId::nuevo(),
            orden,
            titulo,
            origen: OrigenVideo::Archivo(archivo.id),
        };
        guardar(&mut tx, reunion, &video, "archivo").await?;
        tx.confirmar().await?;
        Ok::<_, AppError>(video)
    }
    .await;
    if resultado.is_err() {
        borrar_huerfano(almacen, ctx, &archivo).await;
    }
    resultado
}

/// Agrega al final de la lista un video que está en una URL definida (`http` o `https`).
///
/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.convocar`; [`AppError::NoEncontrado`];
/// [`AppError::Dominio`] si la URL no es válida; [`AppError::Conflicto`] si la reunión ya terminó
/// o la lista está llena.
pub async fn agregar_video_url<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    reunion: ReunionId,
    titulo: &str,
    url: &str,
) -> AppResult<VideoReunion>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxVideos,
{
    ctx.exigir(Permiso::AsambleasConvocar)?;
    let titulo = texto("titulo", titulo, 200)?;
    let url = validar_url_video(url)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let orden = siguiente_orden(&mut tx, reunion).await?;
    let video = VideoReunion {
        id: VideoReunionId::nuevo(),
        orden,
        titulo,
        origen: OrigenVideo::Url(url),
    };
    guardar(&mut tx, reunion, &video, "url").await?;
    tx.confirmar().await?;
    Ok(video)
}

/// Quita un video de la lista (el archivo, si lo había, queda en el almacén de la entidad).
///
/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.convocar`; [`AppError::NoEncontrado`].
pub async fn quitar_video<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    reunion: ReunionId,
    video: VideoReunionId,
) -> AppResult<()>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxVideos,
{
    ctx.exigir(Permiso::AsambleasConvocar)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    reunion_de(&mut tx, reunion).await?;
    if !tx.quitar_video(reunion, video).await? {
        return Err(AppError::NoEncontrado("video"));
    }
    tx.registrar(
        EventoAuditoria::ok(ACCION_VIDEO, "reunion", reunion.as_uuid())
            .con_detalle(DetalleAuditoria::vacio().con("cambio", "quitar")?),
    )
    .await?;
    tx.confirmar().await
}

/// Lugar de un video nuevo (al final) si la reunión admite videos y la lista no está llena.
async fn siguiente_orden<T: TxVideos>(tx: &mut T, reunion: ReunionId) -> AppResult<u16> {
    let r = reunion_de(tx, reunion).await?;
    if matches!(r.estado, EstadoReunion::Cerrada | EstadoReunion::Cancelada) {
        return Err(AppError::Conflicto(
            "la asamblea ya terminó: no se agregan videos".into(),
        ));
    }
    let existentes = tx.videos(reunion).await?;
    if existentes.len() >= MAX_VIDEOS_PROYECCION {
        return Err(AppError::Conflicto(format!(
            "la proyección admite hasta {MAX_VIDEOS_PROYECCION} videos: quite alguno"
        )));
    }
    let ultimo = existentes.iter().map(|v| v.orden).max().unwrap_or(0);
    Ok(ultimo + 1)
}

async fn guardar<T: TxVideos>(
    tx: &mut T,
    reunion: ReunionId,
    video: &VideoReunion,
    origen: &'static str,
) -> AppResult<()> {
    tx.agregar_video(reunion, video).await?;
    tx.registrar(
        EventoAuditoria::ok(ACCION_VIDEO, "reunion", reunion.as_uuid()).con_detalle(
            DetalleAuditoria::vacio()
                .con("cambio", "agregar")?
                .con("origen", origen)?,
        ),
    )
    .await
}
