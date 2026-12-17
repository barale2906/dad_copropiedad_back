//! Importación masiva de mascotas (ADR 0027): una fila por mascota de un bien privado que ya
//! existe, en dos pasos ([`importar_mascotas`] y [`confirmar_mascotas`]).
//!
//! La carga solo **agrega**: una mascota activa del mismo bien, especie y nombre no se vuelve a
//! crear ni se modifica.

use std::collections::{BTreeMap, HashSet};

use domain::{
    BienPrivadoId, EspecieMascota, ImportacionId, NombreArchivo, Permiso, PersonaId,
    TipoImportacion,
    importacion::{
        ErrorFila, clave_texto,
        destino::IndiceBienes,
        mascotas::{FilaMascota, leer_planilla_mascotas},
        planilla::PlanillaLeida,
    },
};

use crate::{
    AppResult, Contexto,
    auditoria::{AccionAuditoria, DetalleAuditoria},
    casos_uso::{
        archivos::{borrar_huerfano, registrar_en},
        censo::{NuevaMascota, registrar_mascota_en},
        importacion_comun::{
            Validacion, contar, exigir_sin_cambios, indice_bienes, marcar_aplicada_en,
            personas_por_documento, recibir, registrar_validacion_en, responsable, validada_en,
            vinculos_en,
        },
    },
    puertos::{
        AlmacenArchivos, LectorPlanillas, RegistroAuditoria, Reloj, RepositorioArchivos,
        RepositorioBienesPrivados, RepositorioCenso, RepositorioImportaciones, RepositorioPersonas,
        RepositorioTitulares, Transaccion, UnidadDeTrabajo,
        copropiedades::{Importacion, ResumenImportacion},
    },
};

pub(crate) const ACCION_IMPORTAR: AccionAuditoria =
    AccionAuditoria::new("importaciones.mascotas.validar");
pub(crate) const ACCION_CONFIRMAR: AccionAuditoria =
    AccionAuditoria::new("importaciones.mascotas.aplicar");

/// Mascota activa ya registrada: bien, especie y nombre comparable.
type ClaveMascota = (BienPrivadoId, EspecieMascota, String);

/// Fila de la vista previa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilaVistaMascota {
    pub fila: u32,
    /// Código del bien al que va.
    pub codigo: String,
    pub especie: EspecieMascota,
    pub nombre: String,
    /// `false` si ya estaba registrada.
    pub agrega: bool,
}

/// Importación registrada y su vista previa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VistaPreviaMascotas {
    pub importacion: Importacion,
    pub filas: Vec<FilaVistaMascota>,
}

/// Estado actual contra el que se valida la planilla.
struct Actual {
    indice: IndiceBienes,
    personas: BTreeMap<String, PersonaId>,
    vinculos: HashSet<(BienPrivadoId, PersonaId)>,
    registradas: HashSet<ClaveMascota>,
}

#[derive(Default)]
struct Analisis {
    nuevas: Vec<(BienPrivadoId, NuevaMascota)>,
    vista: Vec<FilaVistaMascota>,
    errores: Vec<ErrorFila>,
    total_filas: u32,
    bienes: u32,
}

impl Analisis {
    fn resumen(&self) -> ResumenImportacion {
        ResumenImportacion {
            bienes_privados: self.bienes,
            mascotas: contar(self.nuevas.len()),
            ..ResumenImportacion::default()
        }
    }
}

fn nueva(f: &FilaMascota, responsable_id: Option<PersonaId>) -> NuevaMascota {
    NuevaMascota {
        especie: f.especie,
        nombre: f.nombre.clone(),
        raza: f.raza.clone(),
        potencialmente_peligrosa: f.potencialmente_peligrosa,
        poliza_numero: f.poliza_numero.clone(),
        poliza_vence: f.poliza_vence,
        poliza_archivo_id: None,
        vacunas_vencen: f.vacunas_vencen,
        carne_archivo_id: None,
        esterilizada: f.esterilizada,
        foto_archivo_id: None,
        responsable_id,
    }
}

/// Valida la planilla contra el estado actual. Función pura.
fn analizar(planilla: PlanillaLeida<FilaMascota>, actual: &Actual) -> Analisis {
    let mut a = Analisis {
        errores: planilla.errores,
        total_filas: planilla.total_filas,
        ..Analisis::default()
    };
    let mut en_el_archivo = HashSet::new();
    let mut bienes = HashSet::new();
    for f in planilla.filas {
        let bien = match actual.indice.localizar(&f.destino) {
            Ok(bien) => bien,
            Err(e) => {
                a.errores
                    .push(ErrorFila::new(f.fila, Some(e.columna), e.mensaje));
                continue;
            }
        };
        let persona = match responsable(
            &actual.personas,
            &actual.vinculos,
            bien.id,
            f.documento_responsable.as_ref(),
        ) {
            Ok(persona) => persona,
            Err(mensaje) => {
                a.errores.push(ErrorFila::new(
                    f.fila,
                    Some("documento_responsable"),
                    mensaje,
                ));
                continue;
            }
        };
        let clave = (bien.id, f.especie, clave_texto(&f.nombre));
        if !en_el_archivo.insert(clave.clone()) {
            a.errores.push(ErrorFila::new(
                f.fila,
                Some("nombre"),
                "la mascota ya está en otra fila de este bien",
            ));
            continue;
        }
        let agrega = !actual.registradas.contains(&clave);
        bienes.insert(bien.id);
        a.vista.push(FilaVistaMascota {
            fila: f.fila,
            codigo: bien.codigo.as_str().to_owned(),
            especie: f.especie,
            nombre: f.nombre.clone(),
            agrega,
        });
        if agrega {
            a.nuevas.push((bien.id, nueva(&f, persona)));
        }
    }
    a.bienes = contar(bienes.len());
    a.errores.sort_by_key(|e| e.fila);
    a
}

async fn analizar_en<T>(tx: &mut T, filas: &[Vec<String>]) -> AppResult<Analisis>
where
    T: RepositorioBienesPrivados + RepositorioTitulares + RepositorioCenso + RepositorioPersonas,
{
    let planilla = leer_planilla_mascotas(filas);
    let documentos = planilla
        .filas
        .iter()
        .filter_map(|f| f.documento_responsable.as_ref());
    let actual = Actual {
        indice: indice_bienes(tx).await?,
        personas: personas_por_documento(tx, documentos).await?,
        vinculos: vinculos_en(tx).await?,
        registradas: tx
            .mascotas(None, true)
            .await?
            .into_iter()
            .map(|m| (m.bien_privado_id, m.especie, clave_texto(&m.nombre)))
            .collect(),
    };
    Ok(analizar(planilla, &actual))
}

/// Sube y valida una planilla de mascotas. No aplica nada: devuelve la vista previa.
///
/// # Errors
///
/// - [`crate::AppError::SinPermiso`] sin `importaciones.ejecutar`.
/// - [`crate::AppError::Dominio`] si el archivo está vacío, no es CSV/XLSX o es muy grande.
/// - [`crate::AppError::Validacion`] si la planilla no se puede leer.
pub async fn importar_mascotas<U, A, L>(
    unidad: &U,
    almacen: &A,
    lector: &L,
    reloj: &impl Reloj,
    ctx: &Contexto,
    nombre: NombreArchivo,
    contenido: Vec<u8>,
) -> AppResult<VistaPreviaMascotas>
where
    U: UnidadDeTrabajo,
    U::Transaccion: RepositorioArchivos
        + RepositorioImportaciones
        + RepositorioBienesPrivados
        + RepositorioTitulares
        + RepositorioCenso
        + RepositorioPersonas
        + RegistroAuditoria,
    A: AlmacenArchivos,
    L: LectorPlanillas,
{
    ctx.exigir(Permiso::ImportacionesEjecutar)?;
    let (filas, archivo) = recibir(almacen, lector, reloj, ctx, nombre, contenido).await?;
    let resultado = async {
        let mut tx = unidad.iniciar(ctx).await?;
        let analisis = analizar_en(&mut tx, &filas).await?;
        registrar_en(&mut tx, &archivo).await?;
        let validacion = Validacion {
            tipo: TipoImportacion::Mascotas,
            total_filas: analisis.total_filas,
            filas_validas: contar(analisis.vista.len()),
            resumen: analisis.resumen(),
            errores: analisis.errores,
        };
        let importacion =
            registrar_validacion_en(&mut tx, reloj, ctx, &archivo, validacion, ACCION_IMPORTAR)
                .await?;
        tx.confirmar().await?;
        Ok(VistaPreviaMascotas {
            importacion,
            filas: analisis.vista,
        })
    }
    .await;
    if resultado.is_err() {
        borrar_huerfano(almacen, ctx, &archivo).await;
    }
    resultado
}

/// Aplica una importación de mascotas validada, en una sola transacción.
///
/// # Errors
///
/// - [`crate::AppError::SinPermiso`] sin `importaciones.ejecutar`;
///   [`crate::AppError::NoEncontrado`].
/// - [`crate::AppError::Conflicto`] si ya se aplicó, tenía errores o los datos cambiaron desde
///   la vista previa.
pub async fn confirmar_mascotas<U, A, L>(
    unidad: &U,
    almacen: &A,
    lector: &L,
    reloj: &impl Reloj,
    ctx: &Contexto,
    id: ImportacionId,
) -> AppResult<Importacion>
where
    U: UnidadDeTrabajo,
    U::Transaccion: RepositorioArchivos
        + RepositorioImportaciones
        + RepositorioBienesPrivados
        + RepositorioTitulares
        + RepositorioCenso
        + RepositorioPersonas
        + RegistroAuditoria,
    A: AlmacenArchivos,
    L: LectorPlanillas,
{
    ctx.exigir(Permiso::ImportacionesEjecutar)?;
    let mut tx = unidad.iniciar(ctx).await?;
    let (importacion, filas) =
        validada_en(&mut tx, almacen, lector, id, TipoImportacion::Mascotas).await?;
    let analisis = analizar_en(&mut tx, &filas).await?;
    exigir_sin_cambios(&analisis.errores)?;
    let resumen = analisis.resumen();
    for (bien, mascota) in analisis.nuevas {
        registrar_mascota_en(&mut tx, bien, mascota).await?;
    }
    let detalle = DetalleAuditoria::vacio()
        .con("bienes_privados", resumen.bienes_privados)?
        .con("mascotas", resumen.mascotas)?;
    let importacion = marcar_aplicada_en(
        &mut tx,
        reloj,
        importacion,
        resumen,
        detalle,
        ACCION_CONFIRMAR,
    )
    .await?;
    tx.confirmar().await?;
    Ok(importacion)
}

#[cfg(test)]
mod tests {
    use domain::{CodigoBienPrivado, Documento, importacion::destino::BienRegistrado};

    use super::*;

    fn planilla(filas: &[&[&str]]) -> PlanillaLeida<FilaMascota> {
        let todas: Vec<Vec<String>> =
            std::iter::once(&["codigo", "especie", "nombre", "documento_responsable"][..])
                .chain(filas.iter().copied())
                .map(|f| f.iter().map(|c| (*c).to_owned()).collect())
                .collect();
        leer_planilla_mascotas(&todas)
    }

    /// Bienes `101` (con «900» vinculada y el perro «Tobías») y `102` (sin nadie).
    fn actual() -> Actual {
        let registrado = |codigo: &str| BienRegistrado {
            id: BienPrivadoId::nuevo(),
            codigo: CodigoBienPrivado::new(codigo).expect("válido"),
            agrupacion: None,
            numero: None,
        };
        let (uno, dos) = (registrado("101"), registrado("102"));
        let persona = PersonaId::nuevo();
        let documento = Documento::new("900").expect("válido");
        Actual {
            personas: BTreeMap::from([(documento.as_str().to_owned(), persona)]),
            vinculos: HashSet::from([(uno.id, persona)]),
            registradas: HashSet::from([(uno.id, EspecieMascota::Perro, clave_texto("Tobías"))]),
            indice: IndiceBienes::new(vec![uno, dos]),
        }
    }

    #[test]
    fn solo_agrega_las_que_faltan() {
        let a = analizar(
            planilla(&[
                &["101", "perro", "TOBIAS", ""],
                &["101", "gato", "Mía", "900"],
                &["102", "perro", "Tobías", ""],
            ]),
            &actual(),
        );
        assert!(a.errores.is_empty(), "{:?}", a.errores);
        assert_eq!(
            a.vista.iter().map(|f| f.agrega).collect::<Vec<_>>(),
            [false, true, true]
        );
        assert_eq!(a.resumen().mascotas, 2);
        assert!(a.nuevas[0].1.responsable_id.is_some());
    }

    #[test]
    fn el_responsable_debe_ser_del_bien_y_no_se_repiten_filas() {
        let a = analizar(
            planilla(&[
                &["102", "perro", "Rex", "900"],
                &["102", "perro", "Max", "111"],
                &["101", "gato", "Mía", ""],
                &["101", "gato", "mia", ""],
                &["999", "gato", "Sol", ""],
            ]),
            &actual(),
        );
        let columnas: Vec<(u32, Option<&str>)> = a
            .errores
            .iter()
            .map(|e| (e.fila, e.columna.as_deref()))
            .collect();
        assert_eq!(
            columnas,
            [
                (2, Some("documento_responsable")),
                (3, Some("documento_responsable")),
                (5, Some("nombre")),
                (6, Some("codigo")),
            ]
        );
    }
}
