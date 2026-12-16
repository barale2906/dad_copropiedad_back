//! Lo que comparten las importaciones del censo, de mascotas y de vehículos: guardar el archivo,
//! registrar la validación, volver a leerlo al confirmar y ubicar los bienes privados.

use std::collections::{BTreeMap, HashSet};

use domain::{
    BienPrivadoId, ClasificacionArchivo, Documento, EstadoImportacion, ImportacionId,
    NombreArchivo, PersonaId, TipoArchivo, TipoImportacion,
    importacion::{
        ErrorFila,
        destino::{BienRegistrado, IndiceBienes},
    },
};

use crate::{
    AppError, AppResult, Contexto,
    auditoria::{AccionAuditoria, DetalleAuditoria, EventoAuditoria},
    casos_uso::archivos::{ArchivoSubido, nuevo_archivo},
    puertos::{
        AlmacenArchivos, LectorPlanillas, RegistroAuditoria, Reloj, RepositorioArchivos,
        RepositorioBienesPrivados, RepositorioCenso, RepositorioImportaciones, RepositorioPersonas,
        RepositorioTitulares,
        archivos::Archivo,
        copropiedades::{Importacion, ResumenImportacion},
    },
};

pub(crate) fn contar(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Bienes privados activos, con la agrupación y el número registrados.
pub(crate) async fn indice_bienes<T>(tx: &mut T) -> AppResult<IndiceBienes>
where
    T: RepositorioBienesPrivados,
{
    let agrupaciones: BTreeMap<_, _> = tx
        .agrupaciones()
        .await?
        .into_iter()
        .map(|a| (a.id, a.codigo))
        .collect();
    let bienes = tx
        .todos_los_bienes()
        .await?
        .into_iter()
        .filter(|b| b.activo)
        .map(|b| BienRegistrado {
            id: b.id,
            codigo: b.codigo,
            agrupacion: b.agrupacion_id.and_then(|a| agrupaciones.get(&a).cloned()),
            numero: b.numero,
        })
        .collect();
    Ok(IndiceBienes::new(bienes))
}

/// Personas vinculadas hoy a cada bien, como titulares o residentes.
pub(crate) async fn vinculos_en<T>(tx: &mut T) -> AppResult<HashSet<(BienPrivadoId, PersonaId)>>
where
    T: RepositorioTitulares + RepositorioCenso,
{
    let mut vinculos: HashSet<_> = tx
        .contactos_vigentes()
        .await?
        .into_iter()
        .map(|t| (t.bien_privado_id, t.persona_id))
        .collect();
    vinculos.extend(
        tx.residencias(None, false)
            .await?
            .into_iter()
            .map(|r| (r.bien_privado_id, r.persona_id)),
    );
    Ok(vinculos)
}

/// Personas registradas con los documentos de la planilla.
pub(crate) async fn personas_por_documento<'a, T>(
    tx: &mut T,
    documentos: impl Iterator<Item = &'a Documento>,
) -> AppResult<BTreeMap<String, PersonaId>>
where
    T: RepositorioPersonas,
{
    let mut personas = BTreeMap::new();
    let mut vistos = HashSet::new();
    for documento in documentos {
        if vistos.insert(documento.as_str())
            && let Some(p) = tx.persona_por_documento(documento).await?
        {
            personas.insert(documento.as_str().to_owned(), p.id);
        }
    }
    Ok(personas)
}

/// Persona responsable de una mascota o un vehículo: debe ser propietaria o residente de ese
/// bien, lo que además delata una fila que apunta al bien equivocado.
pub(crate) fn responsable(
    personas: &BTreeMap<String, PersonaId>,
    vinculos: &HashSet<(BienPrivadoId, PersonaId)>,
    bien: BienPrivadoId,
    documento: Option<&Documento>,
) -> Result<Option<PersonaId>, &'static str> {
    let Some(documento) = documento else {
        return Ok(None);
    };
    let persona = *personas
        .get(documento.as_str())
        .ok_or("no hay una persona registrada con ese documento: cargue primero el censo")?;
    if vinculos.contains(&(bien, persona)) {
        Ok(Some(persona))
    } else {
        Err("esa persona no es propietaria ni residente de este bien")
    }
}

/// Valida el tipo del archivo, lee sus filas y lo guarda. Si lo que sigue falla, quien llama
/// borra el archivo guardado (`borrar_huerfano`).
pub(crate) async fn recibir<A, L>(
    almacen: &A,
    lector: &L,
    reloj: &impl Reloj,
    ctx: &Contexto,
    nombre: NombreArchivo,
    contenido: Vec<u8>,
) -> AppResult<(Vec<Vec<String>>, Archivo)>
where
    A: AlmacenArchivos,
    L: LectorPlanillas,
{
    let tipo = TipoArchivo::validar_planilla(&contenido)?;
    let filas = lector.leer(tipo, &contenido)?;
    let subido = ArchivoSubido {
        nombre_original: nombre,
        clasificacion: ClasificacionArchivo::Personal,
        contenido,
    };
    let archivo = nuevo_archivo(ctx, almacen, reloj, &subido, tipo);
    almacen.guardar(&archivo.clave, &subido.contenido).await?;
    Ok((filas, archivo))
}

/// Lo que dejó la validación de una planilla.
pub(crate) struct Validacion {
    pub tipo: TipoImportacion,
    pub errores: Vec<ErrorFila>,
    pub total_filas: u32,
    pub filas_validas: u32,
    pub resumen: ResumenImportacion,
}

/// Registra la importación validada (o con errores) y la audita.
pub(crate) async fn registrar_validacion_en<T>(
    tx: &mut T,
    reloj: &impl Reloj,
    ctx: &Contexto,
    archivo: &Archivo,
    validacion: Validacion,
    accion: AccionAuditoria,
) -> AppResult<Importacion>
where
    T: RepositorioImportaciones + RegistroAuditoria,
{
    let importacion = Importacion {
        id: ImportacionId::nuevo(),
        tipo: validacion.tipo,
        archivo_id: archivo.id,
        estado: if validacion.errores.is_empty() {
            EstadoImportacion::Validada
        } else {
            EstadoImportacion::ConErrores
        },
        total_filas: validacion.total_filas,
        filas_validas: validacion.filas_validas,
        errores: validacion.errores,
        resumen: validacion.resumen,
        creada_por: ctx.actor_id,
        creada_en: reloj.ahora(),
        aplicada_en: None,
        revertida_en: None,
        motivo_reversion: None,
    };
    tx.insertar_importacion(&importacion).await?;
    let detalle = DetalleAuditoria::vacio()
        .con("filas", importacion.total_filas)?
        .con("errores", importacion.errores.len())?;
    tx.registrar(
        EventoAuditoria::ok(accion, "importacion", importacion.id.as_uuid()).con_detalle(detalle),
    )
    .await?;
    Ok(importacion)
}

/// Importación de ese tipo lista para aplicar y las filas de su archivo.
pub(crate) async fn validada_en<T, A, L>(
    tx: &mut T,
    almacen: &A,
    lector: &L,
    id: ImportacionId,
    tipo: TipoImportacion,
) -> AppResult<(Importacion, Vec<Vec<String>>)>
where
    T: RepositorioImportaciones + RepositorioArchivos,
    A: AlmacenArchivos,
    L: LectorPlanillas,
{
    let importacion = tx
        .importacion(id)
        .await?
        .filter(|i| i.tipo == tipo)
        .ok_or(AppError::NoEncontrado("importación"))?;
    if importacion.estado != EstadoImportacion::Validada {
        return Err(AppError::Conflicto(
            "solo se aplica una vez una importación sin errores".into(),
        ));
    }
    let archivo = tx
        .buscar(importacion.archivo_id)
        .await?
        .ok_or(AppError::NoEncontrado("archivo"))?;
    let contenido = almacen.obtener(&archivo.clave).await?;
    let filas = lector.leer(archivo.tipo, &contenido)?;
    Ok((importacion, filas))
}

/// Falla si, al confirmar, la planilla ya no es válida.
pub(crate) fn exigir_sin_cambios(errores: &[ErrorFila]) -> AppResult<()> {
    if errores.is_empty() {
        Ok(())
    } else {
        Err(AppError::Conflicto(
            "los datos cambiaron desde la vista previa: importe el archivo de nuevo".into(),
        ))
    }
}

/// Deja la importación aplicada con su resumen y la audita.
pub(crate) async fn marcar_aplicada_en<T>(
    tx: &mut T,
    reloj: &impl Reloj,
    mut importacion: Importacion,
    resumen: ResumenImportacion,
    detalle: DetalleAuditoria,
    accion: AccionAuditoria,
) -> AppResult<Importacion>
where
    T: RepositorioImportaciones + RegistroAuditoria,
{
    let ahora = reloj.ahora();
    tx.marcar_aplicada(importacion.id, &resumen, ahora).await?;
    tx.registrar(
        EventoAuditoria::ok(accion, "importacion", importacion.id.as_uuid()).con_detalle(detalle),
    )
    .await?;
    importacion.estado = EstadoImportacion::Aplicada;
    importacion.resumen = resumen;
    importacion.aplicada_en = Some(ahora);
    Ok(importacion)
}
