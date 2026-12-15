//! Importaciones masivas: `/api/v1/copropiedades/{copropiedad_id}/importaciones/…`.
//!
//! Flujo: `POST /importaciones/bienes-privados` (cuerpo = el archivo CSV o XLSX) devuelve la
//! vista previa con los errores por fila → si no hay errores, `POST /importaciones/{id}/confirmar`
//! lo aplica en una transacción. `GET /importaciones/bienes-privados/plantilla` entrega la
//! plantilla CSV. `GET /importaciones` lista las cargas y `GET`/`POST /importaciones/{id}/reversion`
//! muestran y ejecutan su reversión.

use application::{
    casos_uso::importaciones::{self as uc, FilaVistaPrevia, RevisionReversion, VistaPrevia},
    puertos::{
        RelojSistema,
        copropiedades::{Dependencia, Importacion, RegistrosImportacion, ResumenImportacion},
    },
};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use domain::{
    CuadroCoeficientesId, EstadoImportacion, ImpedimentoReversion, ImportacionId, NombreArchivo,
    TipoArchivo, TipoBienPrivado, importacion::ErrorFila,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};
use uuid::Uuid;

use crate::{
    error::{ApiResult, ErrorRespuesta},
    extractores::{Json, Path, Query},
    openapi::ETIQUETA_IMPORTACIONES,
    paginacion::{PaginaRespuesta, ParametrosPagina},
    sesion::EnCopropiedad,
    state::AppState,
};

/// Plantilla CSV de bienes privados (separada por `;`, como la guarda Excel en español).
pub const PLANTILLA_BIENES_PRIVADOS: &str = "agrupacion;numero;codigo;tipo;area_m2;coeficiente;\
propietario;documento;telefono;correo;porcentaje\n\
T3;506;;apartamento;72,5;0,5230;Ana Pérez;52123456;573001234567;ana@correo.co;50\n\
T3;506;;;;;Luis Gómez;79123456;;;50\n\
T3;P-12;;parqueadero;12;0,0800;;;;;\n";

/// Rutas de importaciones.
pub fn rutas() -> OpenApiRouter<AppState> {
    let limite = usize::try_from(TipoArchivo::Xlsx.tamano_maximo()).unwrap_or(usize::MAX);
    OpenApiRouter::new()
        .routes(routes!(importar))
        .layer(DefaultBodyLimit::max(limite))
        .routes(routes!(plantilla))
        .routes(routes!(ver))
        .routes(routes!(confirmar))
        .routes(routes!(listar))
        .routes(routes!(ver_reversion, revertir))
}

/// Error de una fila (sin el valor de la celda).
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = ErrorFilaImportacionRespuesta)]
pub struct ErrorFilaRespuesta {
    /// Fila como se ve en la hoja de cálculo (la 1 es el encabezado).
    pub fila: u32,
    pub columna: Option<String>,
    pub mensaje: String,
}

impl From<ErrorFila> for ErrorFilaRespuesta {
    fn from(e: ErrorFila) -> Self {
        Self {
            fila: e.fila,
            columna: e.columna,
            mensaje: e.mensaje,
        }
    }
}

/// Resumen de lo que hace (o hizo) la importación.
#[derive(Debug, Serialize, ToSchema)]
pub struct ResumenRespuesta {
    pub bienes_privados: u32,
    pub agrupaciones_nuevas: u32,
    pub titulares: u32,
    /// Solo se conoce al aplicar.
    pub personas_nuevas: u32,
    pub coeficientes: u32,
    /// Borrador con los coeficientes del archivo (actívelo en `/cuadros-coeficientes`).
    pub cuadro_borrador_id: Option<Uuid>,
    /// Importación de usuarios: usuarios de la planilla.
    pub usuarios: u32,
    /// Importación de usuarios: cuántos no tenían cuenta (solo se conoce al aplicar).
    pub cuentas_nuevas: u32,
    /// Importación de empleados: empleados de la planilla, cada uno con su contrato.
    pub empleados: u32,
    /// Importación de novedades de nómina: novedades de la planilla.
    pub novedades: u32,
}

impl From<ResumenImportacion> for ResumenRespuesta {
    fn from(r: ResumenImportacion) -> Self {
        Self {
            bienes_privados: r.bienes_privados,
            agrupaciones_nuevas: r.agrupaciones_nuevas,
            titulares: r.titulares,
            personas_nuevas: r.personas_nuevas,
            coeficientes: r.coeficientes,
            cuadro_borrador_id: r.cuadro_borrador_id.map(CuadroCoeficientesId::as_uuid),
            usuarios: r.usuarios,
            cuentas_nuevas: r.cuentas_nuevas,
            empleados: r.empleados,
            novedades: r.novedades,
        }
    }
}

/// Importación.
#[derive(Debug, Serialize, ToSchema)]
pub struct ImportacionRespuesta {
    pub id: Uuid,
    pub archivo_id: Uuid,
    /// `validada` (se puede confirmar), `con_errores`, `aplicada` o `revertida`.
    #[schema(value_type = crate::esquemas::EstadoImportacion)]
    pub estado: EstadoImportacion,
    pub total_filas: u32,
    pub filas_validas: u32,
    pub errores: Vec<ErrorFilaRespuesta>,
    pub resumen: ResumenRespuesta,
    pub creada_en: DateTime<Utc>,
    pub aplicada_en: Option<DateTime<Utc>>,
    pub revertida_en: Option<DateTime<Utc>>,
    pub motivo_reversion: Option<String>,
}

impl From<Importacion> for ImportacionRespuesta {
    fn from(i: Importacion) -> Self {
        Self {
            id: i.id.as_uuid(),
            archivo_id: i.archivo_id.as_uuid(),
            estado: i.estado,
            total_filas: i.total_filas,
            filas_validas: i.filas_validas,
            errores: i.errores.into_iter().map(Into::into).collect(),
            resumen: i.resumen.into(),
            creada_en: i.creada_en,
            aplicada_en: i.aplicada_en,
            revertida_en: i.revertida_en,
            motivo_reversion: i.motivo_reversion,
        }
    }
}

/// Fila de la vista previa (sin datos personales).
#[derive(Debug, Serialize, ToSchema)]
pub struct FilaVistaPreviaRespuesta {
    pub fila: u32,
    #[schema(example = "T3-506")]
    pub codigo: String,
    #[schema(value_type = crate::esquemas::TipoBienPrivado)]
    pub tipo: TipoBienPrivado,
    pub agrupacion: Option<String>,
    /// La agrupación no existe y se creará.
    pub agrupacion_nueva: bool,
    #[schema(value_type = Option<String>, example = "0.00523")]
    pub coeficiente: Option<Decimal>,
    pub titulares: u32,
}

impl From<FilaVistaPrevia> for FilaVistaPreviaRespuesta {
    fn from(f: FilaVistaPrevia) -> Self {
        Self {
            fila: f.fila,
            codigo: f.codigo.as_str().to_owned(),
            tipo: f.tipo,
            agrupacion_nueva: f.agrupacion.as_ref().is_some_and(|(_, nueva)| *nueva),
            agrupacion: f.agrupacion.map(|(c, _)| c.as_str().to_owned()),
            coeficiente: f.coeficiente.map(|c| c.valor()),
            titulares: f.titulares,
        }
    }
}

/// Importación con su vista previa.
#[derive(Debug, Serialize, ToSchema)]
pub struct VistaPreviaRespuesta {
    pub importacion: ImportacionRespuesta,
    pub filas: Vec<FilaVistaPreviaRespuesta>,
}

impl From<VistaPrevia> for VistaPreviaRespuesta {
    fn from(v: VistaPrevia) -> Self {
        Self {
            importacion: v.importacion.into(),
            filas: v.filas.into_iter().map(Into::into).collect(),
        }
    }
}

/// Nombre del archivo que se sube.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DatosPlanilla {
    #[param(example = "bienes_privados.xlsx")]
    pub nombre: String,
}

/// Sube y valida una planilla de bienes privados (CSV o XLSX). No aplica nada: devuelve la
/// vista previa con los errores por fila. El tipo se detecta por el contenido.
///
/// El `coeficiente` del archivo es un **porcentaje**, con o sin `%` (`0,1755` = 0,1755 %); la
/// vista previa lo devuelve como fracción.
#[utoipa::path(
    post,
    path = "/importaciones/bienes-privados",
    tag = ETIQUETA_IMPORTACIONES,
    security(("bearer" = [])),
    params(("copropiedad_id" = Uuid, Path, description = "Copropiedad"), DatosPlanilla),
    request_body(content = Vec<u8>, content_type = "application/octet-stream",
                 description = "Contenido del CSV o XLSX"),
    responses(
        (status = CREATED, description = "Importación registrada (revise `estado` y `errores`)", body = VistaPreviaRespuesta),
        (status = FORBIDDEN, description = "Sin `importaciones.ejecutar` (`sin_permiso`)", body = ErrorRespuesta),
        (status = UNPROCESSABLE_ENTITY, description = "No es CSV/XLSX o no se puede leer (`validacion`)", body = ErrorRespuesta),
    )
)]
pub async fn importar(
    State(state): State<AppState>,
    en: EnCopropiedad,
    Query(d): Query<DatosPlanilla>,
    cuerpo: Bytes,
) -> ApiResult<(StatusCode, Json<VistaPreviaRespuesta>)> {
    let vista = uc::importar_bienes_privados(
        &state.unidad,
        state.archivos.as_ref(),
        &state.planillas,
        &RelojSistema,
        &en.ctx,
        NombreArchivo::new(&d.nombre)?,
        cuerpo.to_vec(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(vista.into())))
}

/// Plantilla CSV de bienes privados con ejemplos (copropietarios en filas seguidas).
#[utoipa::path(
    get,
    path = "/importaciones/bienes-privados/plantilla",
    tag = ETIQUETA_IMPORTACIONES,
    security(("bearer" = [])),
    params(("copropiedad_id" = Uuid, Path, description = "Copropiedad")),
    responses(
        (status = OK, description = "Plantilla CSV", content_type = "text/csv", body = String),
        (status = FORBIDDEN, description = "No exige permisos: basta un rol en la copropiedad", body = ErrorRespuesta),
    )
)]
pub async fn plantilla(_en: EnCopropiedad) -> Response {
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/csv; charset=utf-8"),
            ),
            (
                header::CONTENT_DISPOSITION,
                HeaderValue::from_static("attachment; filename=\"bienes_privados.csv\""),
            ),
        ],
        PLANTILLA_BIENES_PRIVADOS,
    )
        .into_response()
}

fn id_importacion(ruta: (Uuid, Uuid)) -> ImportacionId {
    ImportacionId::from_uuid(ruta.1)
}

/// Una importación con sus errores y su resumen.
#[utoipa::path(
    get,
    path = "/importaciones/{importacion_id}",
    tag = ETIQUETA_IMPORTACIONES,
    security(("bearer" = [])),
    params(
        ("copropiedad_id" = Uuid, Path, description = "Copropiedad"),
        ("importacion_id" = Uuid, Path, description = "Importación"),
    ),
    responses(
        (status = OK, description = "Importación", body = ImportacionRespuesta),
        (status = NOT_FOUND, description = "No existe", body = ErrorRespuesta),
        (status = FORBIDDEN, description = "Sin `importaciones.ejecutar` (`sin_permiso`)", body = ErrorRespuesta),
    )
)]
pub async fn ver(
    State(state): State<AppState>,
    en: EnCopropiedad,
    Path(ruta): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<ImportacionRespuesta>> {
    Ok(Json(
        uc::ver_importacion(&state.unidad, &en.ctx, id_importacion(ruta))
            .await?
            .into(),
    ))
}

/// Aplica una importación validada en una sola transacción: agrupaciones, bienes privados,
/// propietarios (con su rol si tienen cuenta) y un cuadro **borrador** con los coeficientes.
#[utoipa::path(
    post,
    path = "/importaciones/{importacion_id}/confirmar",
    tag = ETIQUETA_IMPORTACIONES,
    security(("bearer" = [])),
    params(
        ("copropiedad_id" = Uuid, Path, description = "Copropiedad"),
        ("importacion_id" = Uuid, Path, description = "Importación"),
    ),
    responses(
        (status = OK, description = "Aplicada", body = ImportacionRespuesta),
        (status = CONFLICT, description = "Ya aplicada, con errores o los datos cambiaron (`conflicto`)", body = ErrorRespuesta),
        (status = NOT_FOUND, description = "No existe", body = ErrorRespuesta),
        (status = FORBIDDEN, description = "Sin `importaciones.ejecutar` (`sin_permiso`)", body = ErrorRespuesta),
    )
)]
pub async fn confirmar(
    State(state): State<AppState>,
    en: EnCopropiedad,
    Path(ruta): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<ImportacionRespuesta>> {
    let i = uc::confirmar_importacion(
        &state.unidad,
        state.archivos.as_ref(),
        &state.planillas,
        &RelojSistema,
        &en.ctx,
        id_importacion(ruta),
    )
    .await?;
    Ok(Json(i.into()))
}

/// Las cargas de bienes privados, de la más reciente a la más antigua.
#[utoipa::path(
    get,
    path = "/importaciones",
    tag = ETIQUETA_IMPORTACIONES,
    security(("bearer" = [])),
    params(("copropiedad_id" = Uuid, Path, description = "Copropiedad"), ParametrosPagina),
    responses(
        (status = OK, description = "Página de importaciones", body = PaginaRespuesta<ImportacionRespuesta>),
        (status = FORBIDDEN, description = "Sin `importaciones.ejecutar` (`sin_permiso`)", body = ErrorRespuesta),
    )
)]
pub async fn listar(
    State(state): State<AppState>,
    en: EnCopropiedad,
    Query(pagina): Query<ParametrosPagina>,
) -> ApiResult<Json<PaginaRespuesta<ImportacionRespuesta>>> {
    let cargas = uc::listar_importaciones(&state.unidad, &en.ctx, pagina.validar()?).await?;
    Ok(Json(cargas.mapear(ImportacionRespuesta::from).into()))
}

/// Cuántos registros borraría la reversión.
#[derive(Debug, Serialize, ToSchema)]
pub struct RegistrosImportacionRespuesta {
    pub bienes_privados: u32,
    pub personas: u32,
    pub titulares: u32,
    pub agrupaciones: u32,
    pub cuadros: u32,
    /// Bienes y personas editados después de la carga: esos cambios se perderían.
    pub editados: u32,
}

impl From<RegistrosImportacion> for RegistrosImportacionRespuesta {
    fn from(r: RegistrosImportacion) -> Self {
        Self {
            bienes_privados: r.bienes_privados,
            personas: r.personas,
            titulares: r.titulares,
            agrupaciones: r.agrupaciones,
            cuadros: r.cuadros,
            editados: r.editados,
        }
    }
}

/// Algo que usa lo creado y por eso impide revertir.
#[derive(Debug, Serialize, ToSchema)]
pub struct DependenciaImportacionRespuesta {
    /// Tabla que lo usa, `cuadro_activado` o `personas_con_cuenta`.
    #[schema(example = "reservas")]
    pub concepto: String,
    pub cantidad: u32,
}

impl From<Dependencia> for DependenciaImportacionRespuesta {
    fn from(d: Dependencia) -> Self {
        Self {
            concepto: d.concepto,
            cantidad: d.cantidad,
        }
    }
}

/// Lo que pasaría al revertir.
#[derive(Debug, Serialize, ToSchema)]
pub struct RevisionReversionRespuesta {
    /// Por qué no se puede revertir; nulo si se puede.
    #[schema(value_type = Option<crate::esquemas::ImpedimentoReversion>)]
    pub impedimento: Option<ImpedimentoReversion>,
    pub registros: RegistrosImportacionRespuesta,
    pub dependencias: Vec<DependenciaImportacionRespuesta>,
}

impl From<RevisionReversion> for RevisionReversionRespuesta {
    fn from(r: RevisionReversion) -> Self {
        Self {
            impedimento: r.impedimento,
            registros: r.registros.into(),
            dependencias: r.dependencias.into_iter().map(Into::into).collect(),
        }
    }
}

/// Petición de reversión.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ReversionImportacionPeticion {
    /// Por qué se revierte (queda guardado con la importación).
    #[schema(example = "Los coeficientes se cargaron redondeados")]
    pub motivo: String,
}

/// Qué borraría revertir la importación y qué lo impide. No cambia nada.
#[utoipa::path(
    get,
    path = "/importaciones/{importacion_id}/reversion",
    tag = ETIQUETA_IMPORTACIONES,
    security(("bearer" = [])),
    params(
        ("copropiedad_id" = Uuid, Path, description = "Copropiedad"),
        ("importacion_id" = Uuid, Path, description = "Importación"),
    ),
    responses(
        (status = OK, description = "Revisión", body = RevisionReversionRespuesta),
        (status = NOT_FOUND, description = "No existe", body = ErrorRespuesta),
        (status = FORBIDDEN, description = "Sin `importaciones.ejecutar` (`sin_permiso`)", body = ErrorRespuesta),
    )
)]
pub async fn ver_reversion(
    State(state): State<AppState>,
    en: EnCopropiedad,
    Path(ruta): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<RevisionReversionRespuesta>> {
    Ok(Json(
        uc::revisar_reversion(&state.unidad, &en.ctx, id_importacion(ruta))
            .await?
            .into(),
    ))
}

/// Revierte una importación aplicada: borra, todo o nada, los bienes, personas, titulares,
/// agrupaciones y el cuadro borrador que creó.
#[utoipa::path(
    post,
    path = "/importaciones/{importacion_id}/reversion",
    tag = ETIQUETA_IMPORTACIONES,
    security(("bearer" = [])),
    params(
        ("copropiedad_id" = Uuid, Path, description = "Copropiedad"),
        ("importacion_id" = Uuid, Path, description = "Importación"),
    ),
    request_body = ReversionImportacionPeticion,
    responses(
        (status = OK, description = "Revertida", body = ImportacionRespuesta),
        (status = CONFLICT, description = "No está aplicada, no tiene registro o algo usa lo creado (`conflicto`)", body = ErrorRespuesta),
        (status = UNPROCESSABLE_ENTITY, description = "Falta el motivo (`validacion`)", body = ErrorRespuesta),
        (status = NOT_FOUND, description = "No existe", body = ErrorRespuesta),
        (status = FORBIDDEN, description = "Sin `importaciones.ejecutar` (`sin_permiso`)", body = ErrorRespuesta),
    )
)]
pub async fn revertir(
    State(state): State<AppState>,
    en: EnCopropiedad,
    Path(ruta): Path<(Uuid, Uuid)>,
    Json(p): Json<ReversionImportacionPeticion>,
) -> ApiResult<Json<ImportacionRespuesta>> {
    let i = uc::revertir_importacion(
        &state.unidad,
        &RelojSistema,
        &en.ctx,
        id_importacion(ruta),
        &p.motivo,
    )
    .await?;
    Ok(Json(i.into()))
}
