//! Importación masiva de vehículos (ADR 0027): una fila por vehículo de un bien privado que ya
//! existe, en dos pasos ([`importar_vehiculos`] y [`confirmar_vehiculos`]).
//!
//! La carga solo **agrega**. Una placa vigente en el mismo bien no se vuelve a crear; si está en
//! otro bien es un error (nunca se mueve). Sin placa, se agregan los que falten del mismo tipo,
//! marca y color.

use std::collections::{BTreeMap, HashMap, HashSet};

use domain::{
    BienPrivadoId, ImportacionId, NombreArchivo, Permiso, PersonaId, TipoImportacion, TipoVehiculo,
    importacion::{
        ErrorFila, clave_texto,
        destino::IndiceBienes,
        planilla::PlanillaLeida,
        vehiculos::{FilaVehiculo, leer_planilla_vehiculos},
    },
};

use crate::{
    AppResult, Contexto,
    auditoria::{AccionAuditoria, DetalleAuditoria},
    casos_uso::{
        archivos::{borrar_huerfano, registrar_en},
        censo::{NuevoVehiculo, registrar_vehiculo_en},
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
    AccionAuditoria::new("importaciones.vehiculos.validar");
pub(crate) const ACCION_CONFIRMAR: AccionAuditoria =
    AccionAuditoria::new("importaciones.vehiculos.aplicar");

/// Vehículo sin placa: bien, tipo, marca y color comparables.
type ClaveSinPlaca = (BienPrivadoId, TipoVehiculo, String, String);

/// Fila de la vista previa (sin la placa, que es dato personal).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilaVistaVehiculo {
    pub fila: u32,
    /// Código del bien al que va.
    pub codigo: String,
    pub tipo: TipoVehiculo,
    /// `false` si ya estaba registrado.
    pub agrega: bool,
}

/// Importación registrada y su vista previa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VistaPreviaVehiculos {
    pub importacion: Importacion,
    pub filas: Vec<FilaVistaVehiculo>,
}

/// Estado actual contra el que se valida la planilla.
struct Actual {
    indice: IndiceBienes,
    personas: BTreeMap<String, PersonaId>,
    vinculos: HashSet<(BienPrivadoId, PersonaId)>,
    /// Bien de cada placa vigente.
    placas: HashMap<String, BienPrivadoId>,
    /// Cuántos vehículos vigentes sin placa hay de cada clase.
    sin_placa: HashMap<ClaveSinPlaca, usize>,
}

#[derive(Default)]
struct Analisis {
    nuevos: Vec<(BienPrivadoId, NuevoVehiculo)>,
    vista: Vec<FilaVistaVehiculo>,
    errores: Vec<ErrorFila>,
    total_filas: u32,
    bienes: u32,
}

impl Analisis {
    fn resumen(&self) -> ResumenImportacion {
        ResumenImportacion {
            bienes_privados: self.bienes,
            vehiculos: contar(self.nuevos.len()),
            ..ResumenImportacion::default()
        }
    }
}

fn clave_sin_placa(
    bien: BienPrivadoId,
    tipo: TipoVehiculo,
    marca: Option<&str>,
    color: Option<&str>,
) -> ClaveSinPlaca {
    let comparable = |t: Option<&str>| t.map(clave_texto).unwrap_or_default();
    (bien, tipo, comparable(marca), comparable(color))
}

/// Valida la planilla contra el estado actual. Función pura.
fn analizar(planilla: PlanillaLeida<FilaVehiculo>, actual: &Actual) -> Analisis {
    let mut a = Analisis {
        errores: planilla.errores,
        total_filas: planilla.total_filas,
        ..Analisis::default()
    };
    let mut placas_del_archivo = HashSet::new();
    let mut ya_registrados = actual.sin_placa.clone();
    let mut bienes = HashSet::new();
    for f in planilla.filas {
        let mut error = |columna: &str, mensaje: &str| {
            a.errores
                .push(ErrorFila::new(f.fila, Some(columna), mensaje));
        };
        let bien = match actual.indice.localizar(&f.destino) {
            Ok(bien) => bien,
            Err(e) => {
                error(e.columna, e.mensaje);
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
                error("documento_responsable", mensaje);
                continue;
            }
        };
        let agrega = if let Some(placa) = &f.placa {
            if !placas_del_archivo.insert(placa.as_str().to_owned()) {
                error("placa", "la placa ya está en otra fila");
                continue;
            }
            match actual.placas.get(placa.as_str()) {
                Some(otro) if *otro != bien.id => {
                    error("placa", "la placa ya está registrada en otro bien privado");
                    continue;
                }
                registrada => registrada.is_none(),
            }
        } else {
            let clave = clave_sin_placa(bien.id, f.tipo, f.marca.as_deref(), f.color.as_deref());
            match ya_registrados.get_mut(&clave) {
                Some(quedan) if *quedan > 0 => {
                    *quedan -= 1;
                    false
                }
                _ => true,
            }
        };
        bienes.insert(bien.id);
        a.vista.push(FilaVistaVehiculo {
            fila: f.fila,
            codigo: bien.codigo.as_str().to_owned(),
            tipo: f.tipo,
            agrega,
        });
        if agrega {
            a.nuevos.push((
                bien.id,
                NuevoVehiculo {
                    tipo: f.tipo,
                    placa: f.placa,
                    marca: f.marca,
                    color: f.color,
                    persona_id: persona,
                    tarjeta_archivo_id: None,
                },
            ));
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
    let planilla = leer_planilla_vehiculos(filas);
    let documentos = planilla
        .filas
        .iter()
        .filter_map(|f| f.documento_responsable.as_ref());
    let personas = personas_por_documento(tx, documentos).await?;
    let mut placas = HashMap::new();
    let mut sin_placa = HashMap::new();
    for v in tx.vehiculos(None, None, false).await? {
        match &v.placa {
            Some(p) => {
                placas.insert(p.as_str().to_owned(), v.bien_privado_id);
            }
            None => {
                let clave = clave_sin_placa(
                    v.bien_privado_id,
                    v.tipo,
                    v.marca.as_deref(),
                    v.color.as_deref(),
                );
                *sin_placa.entry(clave).or_insert(0) += 1;
            }
        }
    }
    let actual = Actual {
        indice: indice_bienes(tx).await?,
        personas,
        vinculos: vinculos_en(tx).await?,
        placas,
        sin_placa,
    };
    Ok(analizar(planilla, &actual))
}

/// Sube y valida una planilla de vehículos. No aplica nada: devuelve la vista previa.
///
/// # Errors
///
/// - [`crate::AppError::SinPermiso`] sin `importaciones.ejecutar`.
/// - [`crate::AppError::Dominio`] si el archivo está vacío, no es CSV/XLSX o es muy grande.
/// - [`crate::AppError::Validacion`] si la planilla no se puede leer.
pub async fn importar_vehiculos<U, A, L>(
    unidad: &U,
    almacen: &A,
    lector: &L,
    reloj: &impl Reloj,
    ctx: &Contexto,
    nombre: NombreArchivo,
    contenido: Vec<u8>,
) -> AppResult<VistaPreviaVehiculos>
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
            tipo: TipoImportacion::Vehiculos,
            total_filas: analisis.total_filas,
            filas_validas: contar(analisis.vista.len()),
            resumen: analisis.resumen(),
            errores: analisis.errores,
        };
        let importacion =
            registrar_validacion_en(&mut tx, reloj, ctx, &archivo, validacion, ACCION_IMPORTAR)
                .await?;
        tx.confirmar().await?;
        Ok(VistaPreviaVehiculos {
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

/// Aplica una importación de vehículos validada, en una sola transacción.
///
/// # Errors
///
/// - [`crate::AppError::SinPermiso`] sin `importaciones.ejecutar`;
///   [`crate::AppError::NoEncontrado`].
/// - [`crate::AppError::Conflicto`] si ya se aplicó, tenía errores o los datos cambiaron desde
///   la vista previa.
pub async fn confirmar_vehiculos<U, A, L>(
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
        validada_en(&mut tx, almacen, lector, id, TipoImportacion::Vehiculos).await?;
    let analisis = analizar_en(&mut tx, &filas).await?;
    exigir_sin_cambios(&analisis.errores)?;
    let resumen = analisis.resumen();
    for (bien, vehiculo) in analisis.nuevos {
        registrar_vehiculo_en(&mut tx, reloj, bien, vehiculo).await?;
    }
    let detalle = DetalleAuditoria::vacio()
        .con("bienes_privados", resumen.bienes_privados)?
        .con("vehiculos", resumen.vehiculos)?;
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
    use domain::{CodigoBienPrivado, importacion::destino::BienRegistrado};

    use super::*;

    fn planilla(filas: &[&[&str]]) -> PlanillaLeida<FilaVehiculo> {
        let todas: Vec<Vec<String>> = std::iter::once(&["codigo", "tipo", "placa", "color"][..])
            .chain(filas.iter().copied())
            .map(|f| f.iter().map(|c| (*c).to_owned()).collect())
            .collect();
        leer_planilla_vehiculos(&todas)
    }

    /// El bien `101` ya tiene el carro `ABC123` y una bicicleta roja.
    fn actual() -> Actual {
        let registrado = |codigo: &str| BienRegistrado {
            id: BienPrivadoId::nuevo(),
            codigo: CodigoBienPrivado::new(codigo).expect("válido"),
            agrupacion: None,
            numero: None,
        };
        let (uno, dos) = (registrado("101"), registrado("102"));
        Actual {
            personas: BTreeMap::new(),
            vinculos: HashSet::new(),
            placas: HashMap::from([("ABC123".to_owned(), uno.id)]),
            sin_placa: HashMap::from([(
                clave_sin_placa(uno.id, TipoVehiculo::Bicicleta, None, Some("Rojo")),
                1,
            )]),
            indice: IndiceBienes::new(vec![uno, dos]),
        }
    }

    #[test]
    fn agrega_solo_lo_que_falta() {
        let a = analizar(
            planilla(&[
                &["101", "carro", "abc123", ""],
                &["101", "bicicleta", "", "rojo"],
                &["101", "bicicleta", "", "rojo"],
                &["102", "moto", "XYZ12D", ""],
            ]),
            &actual(),
        );
        assert!(a.errores.is_empty(), "{:?}", a.errores);
        assert_eq!(
            a.vista.iter().map(|f| f.agrega).collect::<Vec<_>>(),
            [false, false, true, true]
        );
        assert_eq!(a.resumen().vehiculos, 2);
    }

    #[test]
    fn una_placa_no_cambia_de_bien_ni_se_repite() {
        let a = analizar(
            planilla(&[
                &["102", "carro", "ABC123", ""],
                &["102", "carro", "DEF456", ""],
                &["101", "carro", "def-456", ""],
            ]),
            &actual(),
        );
        let columnas: Vec<(u32, Option<&str>)> = a
            .errores
            .iter()
            .map(|e| (e.fila, e.columna.as_deref()))
            .collect();
        assert_eq!(columnas, [(2, Some("placa")), (4, Some("placa"))]);
    }
}
