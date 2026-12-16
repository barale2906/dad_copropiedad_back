//! Importación masiva del censo (ADR 0027): propietarios, residentes y persona principal de
//! bienes privados **que ya existen**. Mismo flujo en dos pasos que las demás importaciones:
//! [`importar_censo`] guarda el archivo, lo valida y devuelve la vista previa;
//! [`confirmar_censo`] lo vuelve a validar y aplica todo en una transacción.
//!
//! La carga solo **agrega**: no cambia propietarios ya registrados (eso es una transferencia),
//! no termina residencias y no reemplaza a la persona principal. A una persona que ya existe
//! solo se le completan el teléfono, el correo y el tipo de documento que le falten.
//!
//! Ni la auditoría ni los errores guardados repiten valores de las celdas.

use std::collections::{BTreeMap, BTreeSet};

use domain::{
    BienPrivadoId, CalidadResidencia, ConjuntoTitulares, ImportacionId, NombreArchivo, Permiso,
    PersonaId, Porcentaje, ResidenciaId, TipoImportacion, TipoPersona, TipoTitularidad,
    TitularNuevo,
    importacion::{
        ErrorFila,
        censo::{FilaCenso, PlanillaCenso, leer_planilla_censo},
        destino::IndiceBienes,
    },
};

use crate::{
    AppError, AppResult, Contexto,
    auditoria::{AccionAuditoria, DetalleAuditoria, EventoAuditoria},
    casos_uso::{
        archivos::{borrar_huerfano, registrar_en},
        censo::{NuevaResidencia, registrar_residencia_en},
        importacion_comun::{
            Validacion, contar, exigir_sin_cambios, indice_bienes, marcar_aplicada_en,
            personas_por_documento, recibir, registrar_validacion_en, validada_en,
        },
        titulares::{
            ACCION_REGISTRAR, ACCION_REPRESENTANTE, DatosPersona, RefPersona, insertar_conjunto,
            resolver_persona,
        },
    },
    puertos::{
        AlmacenArchivos, LectorPlanillas, RegistroAuditoria, Reloj, RepositorioArchivos,
        RepositorioBienesPrivados, RepositorioCenso, RepositorioImportaciones, RepositorioPersonas,
        RepositorioRoles, RepositorioTitulares, Transaccion, UnidadDeTrabajo,
        copropiedades::{Importacion, Persona, ResumenImportacion},
    },
};

pub(crate) const ACCION_IMPORTAR: AccionAuditoria =
    AccionAuditoria::new("importaciones.censo.validar");
pub(crate) const ACCION_CONFIRMAR: AccionAuditoria =
    AccionAuditoria::new("importaciones.censo.aplicar");

/// Lo ya registrado de un bien privado activo.
#[derive(Debug, Clone, Default)]
pub struct EstadoBien {
    pub id: Option<BienPrivadoId>,
    /// Titulares vigentes y si representan al bien.
    pub titulares: Vec<(PersonaId, bool)>,
    /// Residencias vigentes.
    pub residencias: Vec<ResidenciaActual>,
}

/// Residencia vigente de un bien.
#[derive(Debug, Clone, Copy)]
pub struct ResidenciaActual {
    pub id: ResidenciaId,
    pub persona_id: PersonaId,
    pub calidad: CalidadResidencia,
    pub es_responsable: bool,
}

/// Estado actual contra el que se valida la planilla.
#[derive(Debug, Clone)]
pub struct CensoActual {
    /// Para ubicar el bien de cada fila.
    pub indice: IndiceBienes,
    /// Bienes activos por código.
    pub bienes: BTreeMap<String, EstadoBien>,
    /// Personas ya registradas, por documento (solo las de la planilla).
    pub personas: BTreeMap<String, PersonaId>,
}

/// Residencia que se crearía.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResidenciaPrevista {
    pub documento: String,
    pub calidad: CalidadResidencia,
    pub principal: bool,
}

/// Lo que la planilla agrega a un bien.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanBien {
    pub bien: Option<BienPrivadoId>,
    pub codigo: String,
    /// Una fila por persona (las que ya estaban también).
    pub filas: Vec<FilaCenso>,
    /// Titulares nuevos (documento, porcentaje, representante); vacío si el bien ya tiene.
    pub titulares: Vec<(String, Porcentaje, bool)>,
    /// Titular ya registrado que pasa a representar al bien.
    pub representante: Option<PersonaId>,
    pub residencias: Vec<ResidenciaPrevista>,
    /// Residencia ya registrada que queda como la principal.
    pub responsable: Option<ResidenciaId>,
    /// Documento de la persona principal que indica el archivo.
    pub principal: Option<String>,
}

/// Resultado de validar la planilla contra el estado actual.
#[derive(Debug, Clone, Default)]
pub struct AnalisisCenso {
    pub bienes: Vec<PlanBien>,
    pub errores: Vec<ErrorFila>,
    pub total_filas: u32,
    pub filas_validas: u32,
}

/// Valida las filas de un bien y arma lo que se le agregaría.
fn planear(
    actual: &CensoActual,
    estado: &EstadoBien,
    codigo: String,
    filas: Vec<FilaCenso>,
    errores: &mut Vec<ErrorFila>,
) -> PlanBien {
    let mut error = |fila: u32, columna: &str, mensaje: &str| {
        errores.push(ErrorFila::new(fila, Some(columna), mensaje));
    };
    let persona = |f: &FilaCenso| actual.personas.get(f.documento.as_str()).copied();
    let residencia_de = |p: Option<PersonaId>| {
        p.and_then(|p| estado.residencias.iter().find(|r| r.persona_id == p))
    };
    let primera = filas.first().map_or(1, |f| f.fila);

    let mut documentos = BTreeSet::new();
    for f in &filas {
        if !documentos.insert(f.documento.as_str()) {
            error(
                f.fila,
                "documento",
                "la persona ya está en otra fila de este bien",
            );
        }
    }

    // Una sola persona principal por bien.
    let mut marcadas = filas.iter().filter(|f| f.principal);
    let marcada = marcadas.next();
    for otra in marcadas {
        error(
            otra.fila,
            "principal",
            "solo una persona principal por bien",
        );
    }
    let responsable_actual = estado.residencias.iter().find(|r| r.es_responsable);
    // Sin marca y sin principal registrado, la única persona de la planilla lo es.
    let unica = match filas.as_slice() {
        [f] if responsable_actual.is_none() => Some(f),
        _ => None,
    };
    let principal = marcada.or(unica);
    if marcada.is_none() && responsable_actual.is_none() && filas.len() > 1 {
        error(
            primera,
            "principal",
            "marque una sola persona como principal (principal = si)",
        );
    }

    let mut plan = PlanBien {
        bien: estado.id,
        codigo,
        principal: principal.map(|f| f.documento.as_str().to_owned()),
        ..PlanBien::default()
    };

    // Propietarios: se registran si el bien no tiene; si tiene, deben ser esos.
    let duenos: Vec<&FilaCenso> = filas.iter().filter(|f| f.propietario).collect();
    if estado.titulares.is_empty() {
        let representante = principal
            .filter(|p| p.propietario)
            .or_else(|| duenos.first().copied())
            .map(|f| f.fila);
        for f in &duenos {
            let porcentaje = match f.porcentaje {
                Some(p) => p,
                None if duenos.len() == 1 => Porcentaje::CIEN,
                None => {
                    error(
                        f.fila,
                        "porcentaje",
                        "indique el porcentaje de cada propietario",
                    );
                    continue;
                }
            };
            plan.titulares.push((
                f.documento.as_str().to_owned(),
                porcentaje,
                representante == Some(f.fila),
            ));
        }
        if !duenos.is_empty() && plan.titulares.len() == duenos.len() {
            // Ids provisionales: solo se comprueba la suma y el representante.
            let conjunto = ConjuntoTitulares::new(
                plan.titulares
                    .iter()
                    .zip(1u128..)
                    .map(|((_, porcentaje, es_representante), n)| TitularNuevo {
                        persona_id: PersonaId::from_uuid(uuid::Uuid::from_u128(n)),
                        tipo: TipoTitularidad::Propietario,
                        porcentaje: *porcentaje,
                        es_representante: *es_representante,
                    })
                    .collect(),
            );
            if let Err(domain::DominioError::TitularesInvalidos(m)) = conjunto {
                error(primera, "porcentaje", m);
            }
        }
    } else {
        for f in &duenos {
            if !persona(f).is_some_and(|p| estado.titulares.iter().any(|(t, _)| *t == p)) {
                error(
                    f.fila,
                    "propietario",
                    "el bien ya tiene otros propietarios: registre la transferencia desde su detalle",
                );
            }
        }
        plan.representante = principal
            .filter(|f| f.propietario)
            .and_then(persona)
            .filter(|p| estado.titulares.iter().any(|(t, rep)| t == p && !rep));
    }

    // Residentes.
    for f in &filas {
        let Some(calidad) = f.residencia else {
            continue;
        };
        let es_principal = plan.principal.as_deref() == Some(f.documento.as_str());
        let existente = residencia_de(persona(f));
        if es_principal && responsable_actual.is_some_and(|r| Some(r.persona_id) != persona(f)) {
            error(
                f.fila,
                "principal",
                "el bien ya tiene otra persona principal: termine esa residencia desde su detalle",
            );
        }
        match existente {
            Some(r) if r.calidad != calidad => error(
                f.fila,
                "calidad",
                "la persona ya reside en el bien con otra calidad",
            ),
            Some(r) => {
                if es_principal && responsable_actual.is_none() {
                    plan.responsable = Some(r.id);
                }
            }
            None => {
                if calidad == CalidadResidencia::Tenedor
                    && estado.titulares.is_empty()
                    && duenos.is_empty()
                {
                    error(
                        f.fila,
                        "calidad",
                        "un arrendatario exige que el bien tenga propietario",
                    );
                }
                plan.residencias.push(ResidenciaPrevista {
                    documento: f.documento.as_str().to_owned(),
                    calidad,
                    principal: es_principal && responsable_actual.is_none(),
                });
            }
        }
    }
    plan.filas = filas;
    plan
}

/// Valida la planilla contra el estado actual. Función pura.
pub fn analizar(planilla: PlanillaCenso, actual: &CensoActual) -> AnalisisCenso {
    let mut errores = planilla.errores;
    let mut orden: Vec<String> = Vec::new();
    let mut por_bien: BTreeMap<String, Vec<FilaCenso>> = BTreeMap::new();
    for f in planilla.filas {
        match actual.indice.localizar(&f.destino) {
            Ok(bien) => {
                let codigo = bien.codigo.as_str().to_owned();
                if !por_bien.contains_key(&codigo) {
                    orden.push(codigo.clone());
                }
                por_bien.entry(codigo).or_default().push(f);
            }
            Err(e) => errores.push(ErrorFila::new(f.fila, Some(e.columna), e.mensaje)),
        }
    }
    let bienes = orden
        .into_iter()
        .filter_map(|codigo| {
            let filas = por_bien.remove(&codigo)?;
            let estado = actual.bienes.get(&codigo)?;
            Some(planear(actual, estado, codigo, filas, &mut errores))
        })
        .collect();
    errores.sort_by_key(|e| e.fila);
    let con_error: BTreeSet<u32> = errores.iter().map(|e| e.fila).collect();
    AnalisisCenso {
        bienes,
        total_filas: planilla.total_filas,
        filas_validas: planilla
            .total_filas
            .saturating_sub(u32::try_from(con_error.len()).unwrap_or(u32::MAX)),
        errores,
    }
}

/// Carga lo que hace falta para validar la planilla.
async fn analizar_en<T>(tx: &mut T, filas: &[Vec<String>]) -> AppResult<AnalisisCenso>
where
    T: RepositorioBienesPrivados + RepositorioTitulares + RepositorioCenso + RepositorioPersonas,
{
    let planilla = leer_planilla_censo(filas);
    let indice = indice_bienes(tx).await?;
    let mut bienes = BTreeMap::new();
    let mut codigos: BTreeMap<BienPrivadoId, String> = BTreeMap::new();
    for b in tx
        .todos_los_bienes()
        .await?
        .into_iter()
        .filter(|b| b.activo)
    {
        codigos.insert(b.id, b.codigo.as_str().to_owned());
        bienes.insert(
            b.codigo.as_str().to_owned(),
            EstadoBien {
                id: Some(b.id),
                ..EstadoBien::default()
            },
        );
    }
    for t in tx.contactos_vigentes().await? {
        if let Some(e) = codigos
            .get(&t.bien_privado_id)
            .and_then(|c| bienes.get_mut(c))
        {
            e.titulares.push((t.persona_id, t.es_representante));
        }
    }
    for r in tx.residencias(None, false).await? {
        if let Some(e) = codigos
            .get(&r.bien_privado_id)
            .and_then(|c| bienes.get_mut(c))
        {
            e.residencias.push(ResidenciaActual {
                id: r.id,
                persona_id: r.persona_id,
                calidad: r.calidad,
                es_responsable: r.es_responsable,
            });
        }
    }
    let personas = personas_por_documento(tx, planilla.filas.iter().map(|f| &f.documento)).await?;
    let actual = CensoActual {
        indice,
        bienes,
        personas,
    };
    Ok(analizar(planilla, &actual))
}

fn resumen_previo(a: &AnalisisCenso) -> ResumenImportacion {
    ResumenImportacion {
        bienes_privados: contar(a.bienes.len()),
        titulares: contar(a.bienes.iter().map(|b| b.titulares.len()).sum()),
        residentes: contar(a.bienes.iter().map(|b| b.residencias.len()).sum()),
        ..ResumenImportacion::default()
    }
}

/// Fila de la vista previa (sin datos personales).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilaVistaCenso {
    pub fila: u32,
    pub codigo: String,
    pub propietario: bool,
    /// Calidad en que reside; `None` = no reside.
    pub calidad: Option<CalidadResidencia>,
    pub principal: bool,
    /// La fila agrega un propietario o un residente (si no, ya estaba registrado).
    pub agrega: bool,
}

/// Importación registrada y su vista previa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VistaPreviaCenso {
    pub importacion: Importacion,
    pub filas: Vec<FilaVistaCenso>,
}

fn vista(a: &AnalisisCenso) -> Vec<FilaVistaCenso> {
    let mut filas: Vec<FilaVistaCenso> = a
        .bienes
        .iter()
        .flat_map(|b| {
            b.filas.iter().map(|f| {
                let documento = f.documento.as_str();
                FilaVistaCenso {
                    fila: f.fila,
                    codigo: b.codigo.clone(),
                    propietario: f.propietario,
                    calidad: f.residencia,
                    principal: b.principal.as_deref() == Some(documento),
                    agrega: b.titulares.iter().any(|(d, ..)| d == documento)
                        || b.residencias.iter().any(|r| r.documento == documento),
                }
            })
        })
        .collect();
    filas.sort_by_key(|f| f.fila);
    filas
}

/// Sube y valida una planilla del censo. No aplica nada: devuelve la vista previa.
///
/// # Errors
///
/// - [`AppError::SinPermiso`] sin `importaciones.ejecutar`.
/// - [`AppError::Dominio`] si el archivo está vacío, no es CSV/XLSX o es muy grande.
/// - [`AppError::Validacion`] si la planilla no se puede leer.
pub async fn importar_censo<U, A, L>(
    unidad: &U,
    almacen: &A,
    lector: &L,
    reloj: &impl Reloj,
    ctx: &Contexto,
    nombre: NombreArchivo,
    contenido: Vec<u8>,
) -> AppResult<VistaPreviaCenso>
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
            tipo: TipoImportacion::Censo,
            errores: analisis.errores.clone(),
            total_filas: analisis.total_filas,
            filas_validas: analisis.filas_validas,
            resumen: resumen_previo(&analisis),
        };
        let importacion =
            registrar_validacion_en(&mut tx, reloj, ctx, &archivo, validacion, ACCION_IMPORTAR)
                .await?;
        tx.confirmar().await?;
        Ok(VistaPreviaCenso {
            importacion,
            filas: vista(&analisis),
        })
    }
    .await;
    if resultado.is_err() {
        borrar_huerfano(almacen, ctx, &archivo).await;
    }
    resultado
}

/// Aplica una importación del censo validada, en una sola transacción.
///
/// # Errors
///
/// - [`AppError::SinPermiso`] sin `importaciones.ejecutar`; [`AppError::NoEncontrado`].
/// - [`AppError::Conflicto`] si ya se aplicó, tenía errores o los datos cambiaron desde la
///   vista previa.
pub async fn confirmar_censo<U, A, L>(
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
        + RepositorioRoles
        + RegistroAuditoria,
    A: AlmacenArchivos,
    L: LectorPlanillas,
{
    ctx.exigir(Permiso::ImportacionesEjecutar)?;
    let mut tx = unidad.iniciar(ctx).await?;
    let (importacion, filas) =
        validada_en(&mut tx, almacen, lector, id, TipoImportacion::Censo).await?;
    let analisis = analizar_en(&mut tx, &filas).await?;
    exigir_sin_cambios(&analisis.errores)?;
    let resumen = aplicar(&mut tx, reloj, ctx, &analisis).await?;
    let detalle = DetalleAuditoria::vacio()
        .con("bienes_privados", resumen.bienes_privados)?
        .con("titulares", resumen.titulares)?
        .con("residentes", resumen.residentes)?;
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

/// Resuelve la persona de una fila: la crea o completa lo que le falte a la que ya existe.
async fn persona_de<T>(tx: &mut T, f: &FilaCenso) -> AppResult<(Persona, bool)>
where
    T: RepositorioPersonas,
{
    let (mut persona, nueva) = resolver_persona(
        tx,
        RefPersona::Nueva(DatosPersona {
            tipo: TipoPersona::Natural,
            nombre: f.nombre.clone(),
            documento: f.documento.clone(),
            telefono: f.telefono.clone(),
            correo: f.correo.clone(),
            cuenta_id: None,
            tipo_documento: f.tipo_documento,
        }),
    )
    .await?;
    let falta = (persona.telefono.is_none() && f.telefono.is_some())
        || (persona.correo.is_none() && f.correo.is_some())
        || (persona.tipo_documento.is_none() && f.tipo_documento.is_some());
    if !nueva && falta {
        persona.telefono = persona.telefono.or_else(|| f.telefono.clone());
        persona.correo = persona.correo.or_else(|| f.correo.clone());
        persona.tipo_documento = persona.tipo_documento.or(f.tipo_documento);
        tx.actualizar_persona(&persona).await?;
    }
    Ok((persona, nueva))
}

async fn aplicar<T>(
    tx: &mut T,
    reloj: &impl Reloj,
    ctx: &Contexto,
    analisis: &AnalisisCenso,
) -> AppResult<ResumenImportacion>
where
    T: RepositorioBienesPrivados
        + RepositorioTitulares
        + RepositorioCenso
        + RepositorioPersonas
        + RepositorioRoles
        + RegistroAuditoria,
{
    let mut resumen = resumen_previo(analisis);
    for plan in &analisis.bienes {
        let bien = plan.bien.ok_or(AppError::NoEncontrado("bien privado"))?;
        let mut personas: BTreeMap<&str, Persona> = BTreeMap::new();
        for f in &plan.filas {
            let (p, nueva) = persona_de(tx, f).await?;
            resumen.personas_nuevas += u32::from(nueva);
            personas.insert(f.documento.as_str(), p);
        }
        let de = |documento: &str| {
            personas
                .get(documento)
                .ok_or(AppError::NoEncontrado("persona"))
        };
        if !plan.titulares.is_empty() {
            let mut titulares = Vec::new();
            for (documento, porcentaje, es_representante) in &plan.titulares {
                titulares.push(TitularNuevo {
                    persona_id: de(documento)?.id,
                    tipo: TipoTitularidad::Propietario,
                    porcentaje: *porcentaje,
                    es_representante: *es_representante,
                });
            }
            let conjunto = ConjuntoTitulares::new(titulares)?;
            let todas: Vec<Persona> = personas.values().cloned().collect();
            let creadas = insertar_conjunto(tx, reloj, ctx, bien, &todas, &conjunto, None).await?;
            let detalle = DetalleAuditoria::vacio().con("titulares", creadas.len())?;
            tx.registrar(
                EventoAuditoria::ok(ACCION_REGISTRAR, "bien_privado", bien.as_uuid())
                    .con_detalle(detalle),
            )
            .await?;
        }
        if let Some(persona) = plan.representante {
            tx.designar_representante(bien, persona).await?;
            let detalle = DetalleAuditoria::vacio().con("persona_id", persona.to_string())?;
            tx.registrar(
                EventoAuditoria::ok(ACCION_REPRESENTANTE, "bien_privado", bien.as_uuid())
                    .con_detalle(detalle),
            )
            .await?;
        }
        if let Some(id) = plan.responsable {
            tx.designar_responsable(id).await?;
        }
        if plan.residencias.is_empty() {
            continue;
        }
        let representante = tx
            .titulares_vigentes(bien)
            .await?
            .into_iter()
            .find(|t| t.es_representante)
            .map(|t| t.persona_id);
        for r in &plan.residencias {
            registrar_residencia_en(
                tx,
                reloj,
                ctx,
                bien,
                NuevaResidencia {
                    persona: RefPersona::Existente(de(&r.documento)?.id),
                    calidad: r.calidad,
                    es_responsable: r.principal,
                    autorizado_por: representante
                        .filter(|_| r.calidad == CalidadResidencia::Tenedor),
                    contrato_archivo_id: None,
                },
            )
            .await?;
        }
    }
    Ok(resumen)
}

#[cfg(test)]
mod tests {
    use domain::{
        CodigoBienPrivado, bien_privado::NumeroBienPrivado, importacion::destino::BienRegistrado,
    };
    use rust_decimal::dec;

    use super::*;

    fn planilla(filas: &[&[&str]]) -> PlanillaCenso {
        let encabezado: &[&str] = &[
            "codigo",
            "nombre",
            "documento",
            "propietario",
            "porcentaje",
            "residente",
            "calidad",
            "principal",
        ];
        let todas: Vec<Vec<String>> = std::iter::once(encabezado)
            .chain(filas.iter().copied())
            .map(|f| f.iter().map(|c| (*c).to_owned()).collect())
            .collect();
        leer_planilla_censo(&todas)
    }

    fn persona(n: u128) -> PersonaId {
        PersonaId::from_uuid(uuid::Uuid::from_u128(n))
    }

    /// Bienes `101` (sin nada) y `102` (dueño «900», que además reside como principal).
    fn actual() -> CensoActual {
        let ocupado = EstadoBien {
            id: Some(BienPrivadoId::nuevo()),
            titulares: vec![(persona(1), true)],
            residencias: vec![ResidenciaActual {
                id: ResidenciaId::nuevo(),
                persona_id: persona(1),
                calidad: CalidadResidencia::PropietarioResidente,
                es_responsable: true,
            }],
        };
        let libre = EstadoBien {
            id: Some(BienPrivadoId::nuevo()),
            ..EstadoBien::default()
        };
        let registrado = |codigo: &str, estado: &EstadoBien| BienRegistrado {
            id: estado.id.expect("con id"),
            codigo: CodigoBienPrivado::new(codigo).expect("válido"),
            agrupacion: None,
            numero: Some(NumeroBienPrivado::new(codigo).expect("válido")),
        };
        CensoActual {
            indice: IndiceBienes::new(vec![registrado("101", &libre), registrado("102", &ocupado)]),
            bienes: BTreeMap::from([("101".to_owned(), libre), ("102".to_owned(), ocupado)]),
            personas: BTreeMap::from([("900".to_owned(), persona(1))]),
        }
    }

    fn columnas(a: &AnalisisCenso) -> Vec<(u32, &str)> {
        a.errores
            .iter()
            .filter_map(|e| Some((e.fila, e.columna.as_deref()?)))
            .collect()
    }

    #[test]
    fn registra_duenos_y_residentes_con_un_solo_principal() {
        let a = analizar(
            planilla(&[
                &["101", "Ana", "111", "si", "60", "no", "", ""],
                &["101", "Luis", "222", "si", "40", "no", "", ""],
                &["101", "Eva", "333", "no", "", "si", "tenedor", "si"],
            ]),
            &actual(),
        );
        assert!(a.errores.is_empty(), "{:?}", a.errores);
        let plan = &a.bienes[0];
        assert_eq!(
            plan.titulares,
            [
                (
                    "111".to_owned(),
                    Porcentaje::new(dec!(60)).expect("válido"),
                    true
                ),
                (
                    "222".to_owned(),
                    Porcentaje::new(dec!(40)).expect("válido"),
                    false
                ),
            ]
        );
        assert_eq!(
            plan.residencias,
            [ResidenciaPrevista {
                documento: "333".to_owned(),
                calidad: CalidadResidencia::Tenedor,
                principal: true,
            }]
        );
    }

    #[test]
    fn repetir_lo_registrado_no_agrega_nada() {
        let a = analizar(
            planilla(&[&["102", "Ana", "900", "si", "", "si", "", ""]]),
            &actual(),
        );
        assert!(a.errores.is_empty(), "{:?}", a.errores);
        assert!(a.bienes[0].titulares.is_empty() && a.bienes[0].residencias.is_empty());
        assert!(!vista(&a)[0].agrega);
    }

    #[test]
    fn no_cambia_de_dueno_ni_de_principal() {
        let a = analizar(
            planilla(&[
                &["102", "Otro", "555", "si", "", "no", "", ""],
                &["102", "Eva", "333", "no", "", "si", "familiar", "si"],
            ]),
            &actual(),
        );
        assert_eq!(columnas(&a), [(2, "propietario"), (3, "principal")]);
    }

    #[test]
    fn exige_un_principal_unico_porcentajes_y_bien_existente() {
        let a = analizar(
            planilla(&[
                &["101", "Ana", "111", "si", "", "no", "", ""],
                &["101", "Luis", "222", "si", "", "no", "", ""],
                &["999", "Eva", "333", "si", "", "no", "", ""],
            ]),
            &actual(),
        );
        assert_eq!(
            columnas(&a),
            [
                (2, "principal"),
                (2, "porcentaje"),
                (3, "porcentaje"),
                (4, "codigo")
            ]
        );
        assert_eq!(a.filas_validas, 0);
        let a = analizar(
            planilla(&[
                &["101", "Ana", "111", "si", "50", "no", "", "si"],
                &["101", "Luis", "222", "si", "50", "no", "", "si"],
            ]),
            &actual(),
        );
        assert_eq!(columnas(&a), [(3, "principal")]);
    }

    #[test]
    fn un_arrendatario_exige_propietario() {
        let a = analizar(
            planilla(&[&["101", "Eva", "333", "no", "", "si", "tenedor", ""]]),
            &actual(),
        );
        assert_eq!(columnas(&a), [(2, "calidad")]);
    }
}
