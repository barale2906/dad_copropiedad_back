//! Ciclo de vida de la reunión: crear y configurar, orden del día, documentos, convocar (padrón
//! y envío multicanal con constancia), abrir el registro, instalar con quórum, suspender,
//! reanudar, cerrar, cancelar y convocar la segunda reunión cuando no hubo quórum (art. 41).

use chrono::{DateTime, Datelike, Months, TimeZone, Utc};
use domain::{
    ArchivoId, CalidadRepresentacion, Convocatoria, DominioError, EstadoAutorregistro,
    EstadoPregunta, EstadoPunto, EstadoReunion, MetodoRegistro, Modalidad, MomentoQuorum, Permiso,
    PresenciaId, PuntoOrdenId, ReunionId, TipoDocumentoReunion, TipoReunion,
    asistente::CARGOS_PROHIBIBLES, reserva::Tz, reunion,
};

use super::{
    ACCION_CONVOCAR, ACCION_CREAR, ACCION_EDITAR, ACCION_ENLACE_VIDEO, ACCION_PUNTO, ACCION_RECIBO,
    ACCION_REENVIAR, ACCION_TRANSICIONAR, TxAsambleas, abrir, correo,
    quorum::{calcular_quorum, tomar_foto},
    registro::hash_token,
    reunion_bloqueada, reunion_de, texto, texto_opcional,
    votaciones::{cerrar_en, resumen_final},
    zona_de,
};
use crate::{
    AppError, AppResult, Contexto, Pagina, SolicitudPagina,
    auditoria::{DetalleAuditoria, EventoAuditoria},
    casos_uso::avisos::IDIOMA_PLANTILLAS,
    outbox::{EventoSaliente, MensajeOutbox, PrioridadSalida},
    puertos::{
        RegistroAuditoria, Reloj, RepositorioAsambleas, RepositorioCopropiedad,
        RepositorioPersonas, Transaccion, UnidadDeTrabajo,
        asambleas::{
            AsistenteNuevo, CanalConvocatoria, ConfiguracionReunion, DocumentoReunion,
            EnvioConvocatoria, Presencia, PuntoOrden, Reunion,
        },
        copropiedades::Persona,
        correo::CorreoSaliente,
        mensajeria::{ContenidoSaliente, MensajeSaliente},
    },
    seguridad::token_aleatorio,
};

/// Plantilla de utilidad «convocatoria_asamblea». Parámetros: copropiedad, título, fecha y
/// lugar o enlace. En consultas por escrito lleva el botón «Votar».
pub const PLANTILLA_CONVOCATORIA: &str = "convocatoria_asamblea";

/// Datos de una reunión nueva.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NuevaReunion {
    pub titulo: String,
    pub tipo: TipoReunion,
    pub convocatoria: Convocatoria,
    pub modalidad: Modalidad,
    pub fecha_programada: DateTime<Utc>,
    pub lugar: Option<String>,
    pub enlace_video: Option<String>,
    /// Obligatorio en consultas por escrito (a más tardar un mes después de la fecha).
    pub plazo_respuesta: Option<DateTime<Utc>>,
    pub configuracion: ConfiguracionReunion,
}

fn validar_configuracion(c: &ConfiguracionReunion) -> AppResult<()> {
    if let Some(cargo) = c
        .apoderados_prohibidos
        .iter()
        .find(|p| !CARGOS_PROHIBIBLES.contains(&p.as_str()))
    {
        return Err(AppError::Validacion(format!(
            "`{cargo}` no es un cargo que pueda prohibirse como apoderado"
        )));
    }
    if c.max_bienes_apoderado == Some(0) {
        return Err(AppError::Validacion(
            "`max_bienes_apoderado` debe ser mayor que 0".into(),
        ));
    }
    if c.temporizador_segundos
        .is_some_and(|s| !(10..=86_400).contains(&s))
    {
        return Err(AppError::Validacion(
            "el temporizador va de 10 segundos a 24 horas".into(),
        ));
    }
    Ok(())
}

fn validar_datos(n: &NuevaReunion) -> AppResult<()> {
    validar_configuracion(&n.configuracion)?;
    match (n.modalidad, n.plazo_respuesta) {
        (Modalidad::Escrita, Some(plazo)) => {
            let maximo = n
                .fecha_programada
                .checked_add_months(Months::new(reunion::MESES_CONSULTA_ESCRITA))
                .unwrap_or(n.fecha_programada);
            if plazo <= n.fecha_programada || plazo > maximo {
                return Err(AppError::Validacion(
                    "el plazo de la consulta por escrito va hasta un mes después de su inicio (art. 43)"
                        .into(),
                ));
            }
        }
        (Modalidad::Escrita, None) => {
            return Err(AppError::Validacion(
                "la consulta por escrito necesita `plazo_respuesta`".into(),
            ));
        }
        (_, Some(_)) => {
            return Err(AppError::Validacion(
                "`plazo_respuesta` solo aplica a la consulta por escrito".into(),
            ));
        }
        (_, None) => {}
    }
    Ok(())
}

fn detalle_configuracion(c: &ConfiguracionReunion) -> AppResult<DetalleAuditoria> {
    DetalleAuditoria::vacio()
        .con("base_computo", c.base_computo.as_str())?
        .con("efecto_mora", c.efecto_mora.as_str())?
        .con("max_bienes_apoderado", c.max_bienes_apoderado)?
        .con("exigir_soporte_poder", c.exigir_soporte_poder)?
        .con("apoderados_prohibidos", c.apoderados_prohibidos.clone())
}

/// Enlace de la videollamada: `http(s)` y sin espacios, porque la persona lo abre con un toque
/// (vacío = `None`).
fn enlace_valido(enlace: Option<&str>) -> AppResult<Option<String>> {
    enlace
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(|e| reunion::validar_url_video(e).map_err(AppError::from))
        .transpose()
}

/// ¿La reunión tiene quien se conecte por videollamada?
fn con_videollamada(m: Modalidad) -> bool {
    matches!(m, Modalidad::Virtual | Modalidad::Mixta)
}

/// Crea una reunión en borrador.
///
/// Una asamblea ordinaria que se reúne (no la consulta por escrito) nace con el orden del día
/// habitual ([`reunion::orden_del_dia_ordinaria`]), con los años según la fecha de la reunión
/// en la zona de la copropiedad; la administración lo edita mientras esté en borrador.
///
/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.convocar`; [`AppError::Validacion`] si los datos o
/// la configuración son inválidos; [`AppError::ModuloNoHabilitado`].
pub async fn crear_reunion<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    nueva: NuevaReunion,
) -> AppResult<Reunion>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConvocar)?;
    validar_datos(&nueva)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let r = Reunion {
        id: ReunionId::nuevo(),
        titulo: texto("titulo", &nueva.titulo, 200)?,
        tipo: nueva.tipo,
        convocatoria: nueva.convocatoria,
        modalidad: nueva.modalidad,
        estado: EstadoReunion::Borrador,
        fecha_programada: nueva.fecha_programada,
        lugar: texto_opcional("lugar", nueva.lugar.as_deref(), 300)?,
        enlace_video: enlace_valido(nueva.enlace_video.as_deref())?,
        plazo_respuesta: nueva.plazo_respuesta,
        reunion_origen_id: None,
        configuracion: nueva.configuracion,
        convocada_en: None,
        registro_abierto_en: None,
        registro_cerrado_en: None,
        registro_cerrado_por: None,
        instalada_en: None,
        cerrada_en: None,
        cancelada_en: None,
        motivo_cancelacion: None,
        acta_estado: domain::EstadoActa::Pendiente,
        acta_archivo_id: None,
        acta_firmada_archivo_id: None,
        acta_generada_en: None,
        acta_aprobada_en: None,
        acta_publicada_en: None,
        creada_por: ctx.actor_id,
        creado_en: reloj.ahora(),
    };
    tx.insertar_reunion(&r).await?;
    let (anio, puntos_estandar) = cargar_orden_del_dia_estandar(&mut tx, &r).await?;
    let preguntas_estandar =
        super::votaciones::cargar_preguntas_estandar(&mut tx, &r, anio, &puntos_estandar).await?;
    let detalle = detalle_configuracion(&r.configuracion)?
        .con("tipo", r.tipo.as_str())?
        .con("puntos_estandar", puntos_estandar.len())?
        .con("preguntas_estandar", preguntas_estandar)?
        .con("modalidad", r.modalidad.as_str())?;
    tx.registrar(EventoAuditoria::ok(ACCION_CREAR, "reunion", r.id.as_uuid()).con_detalle(detalle))
        .await?;
    tx.confirmar().await?;
    Ok(r)
}

/// Carga el orden del día habitual en una ordinaria que se reúne; devuelve el año de la
/// asamblea y los puntos creados, en orden (vacío si no aplica).
async fn cargar_orden_del_dia_estandar<T: TxAsambleas>(
    tx: &mut T,
    r: &Reunion,
) -> AppResult<(i32, Vec<PuntoOrdenId>)> {
    let anio = r.fecha_programada.with_timezone(&zona_de(tx).await?).year();
    if r.tipo != TipoReunion::Ordinaria || r.modalidad == Modalidad::Escrita {
        return Ok((anio, Vec::new()));
    }
    let estandar = reunion::orden_del_dia_ordinaria(anio);
    let mut ids = Vec::with_capacity(estandar.len());
    for (i, p) in estandar.iter().enumerate() {
        let orden = u16::try_from(i + 1).map_err(|_| {
            AppError::Validacion("el orden del día estándar es demasiado largo".into())
        })?;
        let punto = PuntoOrden {
            id: PuntoOrdenId::nuevo(),
            orden,
            titulo: texto("titulo", &p.titulo, 300)?,
            descripcion: texto_opcional("descripcion", p.descripcion.as_deref(), 4000)?,
            estado: EstadoPunto::Pendiente,
            iniciado_en: None,
            terminado_en: None,
        };
        tx.guardar_punto(r.id, &punto, true).await?;
        ids.push(punto.id);
    }
    Ok((anio, ids))
}

/// Cambios a una reunión. Los datos de la convocatoria solo se editan en borrador; la
/// configuración (poderes, mora, base, temporizador) hasta antes de instalar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CambiosReunion {
    pub datos: Option<NuevaReunion>,
    pub configuracion: Option<ConfiguracionReunion>,
}

/// Edita la reunión.
///
/// # Errors
///
/// [`AppError::SinPermiso`]; [`AppError::NoEncontrado`]; [`AppError::Dominio`] con
/// `TransicionInvalida` si el estado ya no permite el cambio; [`AppError::Validacion`].
pub async fn editar_reunion<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    id: ReunionId,
    cambios: CambiosReunion,
) -> AppResult<Reunion>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConvocar)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let mut r = reunion_bloqueada(&mut tx, id).await?;
    if let Some(datos) = cambios.datos {
        exigir_editable(&r)?;
        validar_datos(&datos)?;
        r.titulo = texto("titulo", &datos.titulo, 200)?;
        r.tipo = datos.tipo;
        r.convocatoria = datos.convocatoria;
        r.modalidad = datos.modalidad;
        r.fecha_programada = datos.fecha_programada;
        r.lugar = texto_opcional("lugar", datos.lugar.as_deref(), 300)?;
        r.enlace_video = enlace_valido(datos.enlace_video.as_deref())?;
        r.plazo_respuesta = datos.plazo_respuesta;
        r.configuracion = datos.configuracion;
    }
    if let Some(c) = cambios.configuracion {
        if !matches!(
            r.estado,
            EstadoReunion::Borrador | EstadoReunion::Convocada | EstadoReunion::EnRegistro
        ) {
            return Err(AppError::Conflicto(
                "la configuración no cambia después de instalar la reunión".into(),
            ));
        }
        validar_configuracion(&c)?;
        r.configuracion = c;
    }
    tx.actualizar_reunion(&r).await?;
    tx.registrar(
        EventoAuditoria::ok(ACCION_EDITAR, "reunion", r.id.as_uuid())
            .con_detalle(detalle_configuracion(&r.configuracion)?),
    )
    .await?;
    tx.avisar_en_vivo(r.id).await?;
    tx.confirmar().await?;
    Ok(r)
}

/// Define o cambia el enlace de la videollamada de una asamblea virtual o mixta, también después
/// de convocarla y durante la reunión. No hay que avisar a nadie: el enlace no viaja en los
/// mensajes, cada persona ve el vigente en su papeleta.
///
/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.convocar` ni `asambleas.conducir`;
/// [`AppError::NoEncontrado`]; [`AppError::Conflicto`] si la reunión no tiene videollamada o ya
/// terminó; [`AppError::Dominio`] si el enlace no es una dirección `http(s)`.
pub async fn definir_enlace_video<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    id: ReunionId,
    enlace: &str,
) -> AppResult<Reunion>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    if ctx.exigir(Permiso::AsambleasConducir).is_err() {
        ctx.exigir(Permiso::AsambleasConvocar)?;
    }
    let enlace = reunion::validar_url_video(enlace)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let mut r = reunion_bloqueada(&mut tx, id).await?;
    if !con_videollamada(r.modalidad) {
        return Err(AppError::Conflicto(
            "solo una asamblea virtual o mixta tiene videollamada".into(),
        ));
    }
    if matches!(r.estado, EstadoReunion::Cerrada | EstadoReunion::Cancelada) {
        return Err(AppError::Conflicto("la reunión ya terminó".into()));
    }
    r.enlace_video = Some(enlace);
    tx.actualizar_reunion(&r).await?;
    // Sin el enlace en el detalle: quien lo tiene puede entrar a la videollamada.
    tx.registrar(EventoAuditoria::ok(
        ACCION_ENLACE_VIDEO,
        "reunion",
        id.as_uuid(),
    ))
    .await?;
    tx.avisar_en_vivo(id).await?;
    tx.confirmar().await?;
    Ok(r)
}

fn exigir_editable(r: &Reunion) -> AppResult<()> {
    if r.estado.editable() {
        Ok(())
    } else {
        Err(AppError::Conflicto(
            "la reunión ya fue convocada: su convocatoria no se edita".into(),
        ))
    }
}

/// Una reunión con su orden del día y documentos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetalleReunion {
    pub reunion: Reunion,
    pub puntos: Vec<PuntoOrden>,
    pub documentos: Vec<DocumentoReunion>,
}

/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.ver`; [`AppError::NoEncontrado`].
pub async fn ver_reunion<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    id: ReunionId,
) -> AppResult<DetalleReunion>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasVer)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let reunion = reunion_de(&mut tx, id).await?;
    Ok(DetalleReunion {
        puntos: tx.puntos(id).await?,
        documentos: tx.documentos(id).await?,
        reunion,
    })
}

/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.ver`.
pub async fn listar_reuniones<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    estado: Option<EstadoReunion>,
    pagina: SolicitudPagina,
) -> AppResult<Pagina<Reunion>>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasVer)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    tx.reuniones(estado, pagina).await
}

// ---------------------------------------------------------------------------------------------
// Orden del día y documentos
// ---------------------------------------------------------------------------------------------

/// Datos de un punto del orden del día.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatosPunto {
    pub orden: u16,
    pub titulo: String,
    pub descripcion: Option<String>,
}

/// Crea (`id = None`) o edita un punto del orden del día (solo en borrador).
///
/// # Errors
///
/// [`AppError::SinPermiso`]; [`AppError::NoEncontrado`]; [`AppError::Conflicto`] si la
/// reunión ya se convocó; [`AppError::Validacion`].
pub async fn guardar_punto<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    reunion: ReunionId,
    id: Option<PuntoOrdenId>,
    datos: DatosPunto,
) -> AppResult<PuntoOrden>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConvocar)?;
    let DatosPunto {
        orden,
        titulo,
        descripcion,
    } = datos;
    if orden == 0 {
        return Err(AppError::Validacion("`orden` empieza en 1".into()));
    }
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let r = reunion_de(&mut tx, reunion).await?;
    exigir_editable(&r)?;
    let puntos = tx.puntos(reunion).await?;
    if let Some(id) = id
        && !puntos.iter().any(|p| p.id == id)
    {
        return Err(AppError::NoEncontrado("punto del orden del día"));
    }
    if puntos.iter().any(|p| p.orden == orden && Some(p.id) != id) {
        return Err(AppError::Conflicto("ya hay un punto con ese orden".into()));
    }
    let punto = PuntoOrden {
        id: id.unwrap_or_else(PuntoOrdenId::nuevo),
        orden,
        titulo: texto("titulo", &titulo, 300)?,
        descripcion: texto_opcional("descripcion", descripcion.as_deref(), 4000)?,
        estado: EstadoPunto::Pendiente,
        iniciado_en: None,
        terminado_en: None,
    };
    tx.guardar_punto(reunion, &punto, id.is_none()).await?;
    tx.registrar(EventoAuditoria::ok(
        ACCION_PUNTO,
        "punto_orden_dia",
        punto.id.as_uuid(),
    ))
    .await?;
    tx.confirmar().await?;
    Ok(punto)
}

/// Elimina un punto (solo en borrador).
///
/// # Errors
///
/// [`AppError::SinPermiso`]; [`AppError::NoEncontrado`]; [`AppError::Conflicto`].
pub async fn eliminar_punto<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    reunion: ReunionId,
    id: PuntoOrdenId,
) -> AppResult<()>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConvocar)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    exigir_editable(&reunion_de(&mut tx, reunion).await?)?;
    if !tx.puntos(reunion).await?.iter().any(|p| p.id == id) || !tx.eliminar_punto(id).await? {
        return Err(AppError::NoEncontrado("punto del orden del día"));
    }
    tx.registrar(EventoAuditoria::ok(
        ACCION_PUNTO,
        "punto_orden_dia",
        id.as_uuid(),
    ))
    .await?;
    tx.confirmar().await
}

/// Reordena los puntos que aún no se tratan (arrastrar y soltar): en borrador, convocada o
/// durante la reunión. `orden` trae los ids de los puntos `pendiente` en el orden deseado;
/// los ya tratados (en curso, terminados o aplazados) conservan su posición.
///
/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.convocar` ni `asambleas.conducir`;
/// [`AppError::NoEncontrado`]; [`AppError::Conflicto`] si la reunión terminó;
/// [`AppError::Dominio`] si `orden` no es exactamente el conjunto de puntos pendientes.
pub async fn reordenar_puntos<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    reunion: ReunionId,
    orden: &[PuntoOrdenId],
) -> AppResult<Vec<PuntoOrden>>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    super::votaciones::exigir_preparacion(ctx)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    super::votaciones::exigir_no_terminada(&reunion_bloqueada(&mut tx, reunion).await?)?;
    let movibles: Vec<(PuntoOrdenId, u16)> = tx
        .puntos(reunion)
        .await?
        .iter()
        .filter(|p| p.estado == EstadoPunto::Pendiente)
        .map(|p| (p.id, p.orden))
        .collect();
    let cambios = reunion::reordenar(&movibles, orden)?;
    if !cambios.is_empty() {
        tx.reordenar_puntos(reunion, &cambios).await?;
        tx.registrar(
            EventoAuditoria::ok(ACCION_PUNTO, "reunion", reunion.as_uuid())
                .con_detalle(DetalleAuditoria::vacio().con("movidos", cambios.len())?),
        )
        .await?;
        tx.avisar_en_vivo(reunion).await?;
    }
    let puntos = tx.puntos(reunion).await?;
    tx.confirmar().await?;
    Ok(puntos)
}

/// Avanza un punto del orden del día durante la reunión (en curso, terminado, aplazado).
///
/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.conducir`; [`AppError::NoEncontrado`];
/// [`AppError::Dominio`] si la transición no es válida o la reunión no está instalada.
pub async fn cambiar_estado_punto<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    reunion: ReunionId,
    id: PuntoOrdenId,
    hacia: EstadoPunto,
) -> AppResult<PuntoOrden>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConducir)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    reunion_de(&mut tx, reunion)
        .await?
        .estado
        .exigir_instalada()?;
    let mut punto = tx
        .puntos(reunion)
        .await?
        .into_iter()
        .find(|p| p.id == id)
        .ok_or(AppError::NoEncontrado("punto del orden del día"))?;
    punto.estado = punto.estado.transicionar(hacia)?;
    let ahora = reloj.ahora();
    match hacia {
        EstadoPunto::EnCurso => punto.iniciado_en = Some(ahora),
        EstadoPunto::Terminado | EstadoPunto::Aplazado => punto.terminado_en = Some(ahora),
        EstadoPunto::Pendiente => {}
    }
    tx.guardar_punto(reunion, &punto, false).await?;
    tx.registrar(
        EventoAuditoria::ok(ACCION_PUNTO, "punto_orden_dia", id.as_uuid())
            .con_detalle(DetalleAuditoria::vacio().con("estado", hacia.as_str())?),
    )
    .await?;
    tx.avisar_en_vivo(reunion).await?;
    tx.confirmar().await?;
    Ok(punto)
}

/// Anexa un documento a la convocatoria (en borrador o ya convocada).
///
/// # Errors
///
/// [`AppError::SinPermiso`]; [`AppError::NoEncontrado`]; [`AppError::Conflicto`].
pub async fn agregar_documento<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    reunion: ReunionId,
    archivo_id: ArchivoId,
    tipo: TipoDocumentoReunion,
    titulo: &str,
) -> AppResult<DocumentoReunion>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConvocar)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let r = reunion_de(&mut tx, reunion).await?;
    if !matches!(r.estado, EstadoReunion::Borrador | EstadoReunion::Convocada) {
        return Err(AppError::Conflicto(
            "los anexos se agregan antes del día de la reunión".into(),
        ));
    }
    let d = DocumentoReunion {
        archivo_id,
        tipo,
        titulo: texto("titulo", titulo, 200)?,
    };
    tx.agregar_documento(reunion, &d).await?;
    tx.registrar(EventoAuditoria::ok(
        ACCION_EDITAR,
        "reunion",
        reunion.as_uuid(),
    ))
    .await?;
    tx.confirmar().await?;
    Ok(d)
}

/// Quita un anexo.
///
/// # Errors
///
/// [`AppError::SinPermiso`]; [`AppError::NoEncontrado`].
pub async fn quitar_documento<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    reunion: ReunionId,
    archivo_id: ArchivoId,
) -> AppResult<()>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConvocar)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    reunion_de(&mut tx, reunion).await?;
    if !tx.quitar_documento(reunion, archivo_id).await? {
        return Err(AppError::NoEncontrado("documento"));
    }
    tx.registrar(EventoAuditoria::ok(
        ACCION_EDITAR,
        "reunion",
        reunion.as_uuid(),
    ))
    .await?;
    tx.confirmar().await
}

// ---------------------------------------------------------------------------------------------
// Transiciones
// ---------------------------------------------------------------------------------------------

/// Aplica la transición y sus marcas de tiempo.
pub(crate) fn transicionar(
    r: &mut Reunion,
    hacia: EstadoReunion,
    ahora: DateTime<Utc>,
) -> AppResult<()> {
    r.estado = r.estado.transicionar(hacia)?;
    match hacia {
        EstadoReunion::Convocada => r.convocada_en = Some(ahora),
        EstadoReunion::EnRegistro => r.registro_abierto_en = Some(ahora),
        EstadoReunion::Instalada => {
            r.instalada_en.get_or_insert(ahora);
        }
        EstadoReunion::Cerrada => r.cerrada_en = Some(ahora),
        EstadoReunion::Cancelada => r.cancelada_en = Some(ahora),
        EstadoReunion::Borrador | EstadoReunion::Suspendida => {}
    }
    Ok(())
}

async fn auditar_transicion<T: TxAsambleas>(tx: &mut T, r: &Reunion) -> AppResult<()> {
    tx.registrar(
        EventoAuditoria::ok(ACCION_TRANSICIONAR, "reunion", r.id.as_uuid())
            .con_detalle(DetalleAuditoria::vacio().con("estado", r.estado.as_str())?),
    )
    .await
}

/// Opciones del envío de la convocatoria.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnvioConvocatoriaOpciones<'a> {
    pub whatsapp: bool,
    pub correo: bool,
    /// Dirección pública de la aplicación web (`WEB_URL_PUBLICA`, sin `/` final). Con ella la
    /// convocatoria lleva el enlace personal (confirmar, registrarse y entrar); sin ella sale sin
    /// enlace.
    pub url_web: Option<&'a str>,
}

impl Default for EnvioConvocatoriaOpciones<'_> {
    fn default() -> Self {
        Self {
            whatsapp: true,
            correo: true,
            url_web: None,
        }
    }
}

/// Resumen de la convocatoria.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultadoConvocatoria {
    pub reunion: Reunion,
    pub bienes_padron: u32,
    pub envios_whatsapp: u32,
    pub envios_correo: u32,
    /// Representantes sin teléfono ni correo (hay que convocarlos por otro medio).
    pub sin_contacto: u32,
}

/// Convoca la reunión: fija el padrón (coeficientes del cuadro vigente y representantes) y
/// envía la convocatoria por WhatsApp (plantilla) y correo a cada representante, dejando
/// constancia de cada envío. En una consulta por escrito, además, habilita a cada
/// representante y la deja instalada hasta su plazo.
///
/// # Errors
///
/// [`AppError::SinPermiso`]; [`AppError::NoEncontrado`]; [`AppError::Dominio`] si no está en
/// borrador; [`AppError::Validacion`] si la fecha de la reunión ya pasó, no tiene orden del
/// día, le falta el enlace de la videollamada (virtual o mixta) o no hay coeficientes vigentes. La antelación legal (art. 39) no bloquea: se audita.
pub async fn convocar<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    id: ReunionId,
    envio: EnvioConvocatoriaOpciones<'_>,
) -> AppResult<ResultadoConvocatoria>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConvocar)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let resultado = convocar_en(&mut tx, reloj, ctx, id, envio).await?;
    tx.confirmar().await?;
    Ok(resultado)
}

pub(crate) async fn convocar_en<T: TxAsambleas>(
    tx: &mut T,
    reloj: &impl Reloj,
    ctx: &Contexto,
    id: ReunionId,
    envio: EnvioConvocatoriaOpciones<'_>,
) -> AppResult<ResultadoConvocatoria> {
    let ahora = reloj.ahora();
    let tz = zona_de(tx).await?;
    let mut r = reunion_bloqueada(tx, id).await?;
    let escrita = r.modalidad == Modalidad::Escrita;
    let dias = reunion::dias_de_antelacion(
        ahora.with_timezone(&tz).date_naive(),
        r.fecha_programada.with_timezone(&tz).date_naive(),
    );
    if r.convocatoria == Convocatoria::Primera && !escrita && dias < 0 {
        return Err(AppError::Validacion(
            "la fecha de la reunión ya pasó".into(),
        ));
    }
    if escrita {
        if tx.preguntas(id).await?.is_empty() {
            return Err(AppError::Validacion(
                "la consulta por escrito necesita al menos una pregunta".into(),
            ));
        }
    } else if tx.puntos(id).await?.is_empty() {
        return Err(AppError::Validacion(
            "la convocatoria debe incluir el orden del día (art. 39)".into(),
        ));
    }
    if con_videollamada(r.modalidad) && r.enlace_video.is_none() {
        return Err(AppError::Validacion(
            "falta el enlace de la videollamada: sin él, quien se conecte no podrá entrar".into(),
        ));
    }
    transicionar(&mut r, EstadoReunion::Convocada, ahora)?;

    let bienes = tx.bienes_para_padron().await?;
    if bienes.is_empty() {
        return Err(AppError::Validacion(
            "no hay bienes privados con coeficiente vigente: active el cuadro de coeficientes"
                .into(),
        ));
    }
    tx.insertar_padron(id, &bienes).await?;
    if !escrita {
        super::autorregistro::generar_codigos_en(tx, id, &bienes).await?;
    }

    let ficha = tx
        .ficha()
        .await?
        .ok_or(AppError::NoEncontrado("copropiedad"))?;
    let mut representantes: Vec<_> = bienes.iter().filter_map(|b| b.representante).collect();
    representantes.sort();
    representantes.dedup();
    let sin_representante = bienes.iter().filter(|b| b.representante.is_none()).count();

    let mut resultado = ResultadoConvocatoria {
        reunion: r.clone(),
        bienes_padron: u32::try_from(bienes.len()).unwrap_or(u32::MAX),
        envios_whatsapp: 0,
        envios_correo: 0,
        sin_contacto: u32::try_from(sin_representante).unwrap_or(u32::MAX),
    };
    let puntos = tx.puntos(id).await?;
    let aviso = Aviso::nuevo(&r, &ficha.nombre, tz, &puntos);
    // Los códigos de registro viajan en el correo de toda asamblea con registro (no la escrita).
    let codigos = if !escrita {
        super::autorregistro::codigos_por_representante(tx, id).await?
    } else {
        Vec::new()
    };
    for persona_id in representantes {
        let Some(persona) = tx.persona(persona_id).await? else {
            continue;
        };
        let mut asistente = None;
        if escrita {
            let a = AsistenteNuevo {
                id: domain::AsistenteId::nuevo(),
                reunion_id: id,
                persona_id,
                metodo: MetodoRegistro::Consulta,
                telefono: persona.telefono.as_ref().map(|t| t.as_str().to_owned()),
                registrado_por: ctx.actor_id,
                creado_en: ahora,
            };
            tx.insertar_asistente(&a).await?;
            for b in bienes
                .iter()
                .filter(|b| b.representante == Some(persona_id))
            {
                tx.vincular_bien(
                    id,
                    a.id,
                    b.bien_privado_id,
                    CalidadRepresentacion::Propietario,
                    None,
                    ahora,
                )
                .await?;
            }
            tx.abrir_presencia(
                id,
                &Presencia {
                    id: PresenciaId::nuevo(),
                    asistente_id: a.id,
                    entrada_en: ahora,
                    salida_en: None,
                    motivo_salida: None,
                    detalle_salida: None,
                    registrada_por: ctx.actor_id,
                },
            )
            .await?;
            asistente = Some(a.id);
        }
        let suyos = codigos
            .iter()
            .find(|g| g.representante == Some(persona_id))
            .map(|g| g.bienes.as_slice())
            .unwrap_or_default();
        let enviados = enviar_convocatoria(
            tx,
            ctx,
            &r,
            &aviso,
            Destinatario {
                persona: &persona,
                asistente,
                codigos: suyos,
            },
            envio,
        )
        .await?;
        resultado.sumar(enviados);
    }

    if escrita {
        // La consulta queda «instalada» hasta su plazo: solo así sus preguntas reciben votos.
        transicionar(&mut r, EstadoReunion::EnRegistro, ahora)?;
        transicionar(&mut r, EstadoReunion::Instalada, ahora)?;
    }
    tx.actualizar_reunion(&r).await?;
    if escrita {
        for p in tx.preguntas(id).await? {
            if p.pregunta.estado == EstadoPregunta::Borrador {
                super::votaciones::abrir_en(tx, reloj, ctx, &r, p.pregunta.id, r.plazo_respuesta)
                    .await?;
            }
        }
    }
    let detalle = DetalleAuditoria::vacio()
        .con("dias_antelacion", dias)?
        .con(
            "antelacion_legal",
            reunion::cumple_antelacion_legal(r.tipo, dias),
        )?
        .con("bienes_padron", resultado.bienes_padron)?
        .con("envios_whatsapp", resultado.envios_whatsapp)?
        .con("envios_buzon", resultado.envios_correo)?
        .con("sin_contacto", resultado.sin_contacto)?;
    tx.registrar(
        EventoAuditoria::ok(ACCION_CONVOCAR, "reunion", id.as_uuid()).con_detalle(detalle),
    )
    .await?;
    resultado.reunion = r;
    Ok(resultado)
}

impl ResultadoConvocatoria {
    fn sumar(&mut self, e: Enviados) {
        self.envios_whatsapp += u32::from(e.whatsapp);
        self.envios_correo += u32::from(e.correo);
        self.sin_contacto += u32::from(!e.whatsapp && !e.correo);
    }
}

/// Lo que es igual para todos los destinatarios de una convocatoria.
struct Aviso {
    copropiedad: String,
    fecha: String,
    plazo: Option<String>,
    /// Títulos del orden del día.
    puntos: Vec<String>,
}

impl Aviso {
    fn nuevo(r: &Reunion, copropiedad: &str, tz: Tz, puntos: &[PuntoOrden]) -> Self {
        Self {
            copropiedad: copropiedad.to_owned(),
            fecha: correo::fecha_larga(r.fecha_programada, tz),
            plazo: r.plazo_respuesta.map(|p| correo::fecha_larga(p, tz)),
            puntos: puntos.iter().map(|p| p.titulo.clone()).collect(),
        }
    }
}

/// Dirección de la página personal de la convocatoria: confirmar que la recibió, registrarse,
/// ver el estado del registro y entrar a la asamblea. El token va en el fragmento, que no llega
/// al servidor de la web ni a sus registros.
fn enlace_personal(url_web: &str, ctx: &Contexto, token: &str) -> String {
    format!(
        "{}/recibido/{}#t={token}",
        url_web.trim_end_matches('/'),
        ctx.tenant_id.as_uuid()
    )
}

/// Canales por los que salió la convocatoria a una persona.
#[derive(Clone, Copy)]
struct Enviados {
    whatsapp: bool,
    correo: bool,
}

/// A quién se le envía la convocatoria y con qué datos propios.
struct Destinatario<'a> {
    persona: &'a Persona,
    /// Su asistente, si ya existe (lleva el botón «Confirmar» de WhatsApp).
    asistente: Option<domain::AsistenteId>,
    /// Código de cada bien que representa y su código de registro (toda asamblea con registro).
    codigos: &'a [(String, String)],
}

/// Envía la convocatoria a un representante y deja la constancia de cada canal.
async fn enviar_convocatoria<T: TxAsambleas>(
    tx: &mut T,
    ctx: &Contexto,
    r: &Reunion,
    aviso: &Aviso,
    destino: Destinatario<'_>,
    envio: EnvioConvocatoriaOpciones<'_>,
) -> AppResult<Enviados> {
    let Destinatario {
        persona,
        asistente,
        codigos,
    } = destino;
    let mut enviados = Enviados {
        whatsapp: false,
        correo: false,
    };
    if envio.whatsapp
        && let Some(tel) = &persona.telefono
        && let Some(linea) = tx.elegir_linea().await?
    {
        let botones = asistente
            .map(|a| vec![super::whatsapp::payload_confirmar(ctx.tenant_id, a)])
            .unwrap_or_default();
        // Quien solo tiene celular también necesita su enlace para registrarse y conectarse. En
        // la consulta por escrito no va: la plantilla ya trae el botón «Votar».
        let token = match envio.url_web {
            Some(_) if !codigos.is_empty() => Some(token_aleatorio()?),
            _ => None,
        };
        let donde = super::corto(&correo::donde(r), 120);
        let donde = match (envio.url_web, &token) {
            (Some(web), Some(t)) => format!(
                "{donde}. Confirme y regístrese aquí: {}",
                enlace_personal(web, ctx, t)
            ),
            _ => donde,
        };
        let evento = EventoSaliente {
            prioridad: PrioridadSalida::Recordatorio,
            mensaje: MensajeOutbox::WhatsApp(MensajeSaliente {
                linea: linea.clone(),
                telefono: tel.as_str().to_owned(),
                contenido: ContenidoSaliente::Plantilla {
                    nombre: PLANTILLA_CONVOCATORIA.into(),
                    idioma: IDIOMA_PLANTILLAS.into(),
                    parametros: vec![
                        super::corto(&aviso.copropiedad, 60),
                        super::corto(&r.titulo, 100),
                        aviso.fecha.clone(),
                        donde,
                    ],
                    botones,
                },
            }),
        };
        let outbox = tx.encolar_de_reunion(r.id, &evento).await?;
        tx.registrar_envio_convocatoria(r.id, persona.id, CanalConvocatoria::Whatsapp, outbox)
            .await?;
        if let Some(token) = token {
            tx.registrar_recibo_convocatoria(r.id, persona.id, outbox, &hash_token(&token))
                .await?;
        }
        if let Some(a) = asistente {
            tx.actualizar_medios(a, Some(tel.as_str()), Some(&linea), None, Some(outbox))
                .await?;
        }
        enviados.whatsapp = true;
    }
    if envio.correo
        && let Some(para) = &persona.correo
    {
        // Un solo enlace. El correo no tiene acuse de lectura: confirmar ahí es la prueba.
        let token = match envio.url_web {
            Some(_) => Some(token_aleatorio()?),
            None => None,
        };
        let enlace = envio
            .url_web
            .zip(token.as_deref())
            .map(|(web, t)| enlace_personal(web, ctx, t));
        let datos = correo::DatosConvocatoria {
            copropiedad: &aviso.copropiedad,
            reunion: r,
            nombre: &persona.nombre,
            fecha: &aviso.fecha,
            plazo: aviso.plazo.as_deref(),
            puntos: &aviso.puntos,
            codigos,
            enlace: enlace.as_deref(),
        };
        let evento = EventoSaliente {
            prioridad: PrioridadSalida::Recordatorio,
            mensaje: MensajeOutbox::Correo(CorreoSaliente {
                remitente: None,
                para: para.clone(),
                asunto: format!("Convocatoria: {} — {}", r.titulo, aviso.copropiedad),
                texto: datos.texto(),
                html: Some(datos.html()),
                adjuntos: Vec::new(),
            }),
        };
        let outbox = tx.encolar_de_reunion(r.id, &evento).await?;
        tx.registrar_envio_convocatoria(r.id, persona.id, CanalConvocatoria::Correo, outbox)
            .await?;
        if let Some(token) = token {
            tx.registrar_recibo_convocatoria(r.id, persona.id, outbox, &hash_token(&token))
                .await?;
        }
        enviados.correo = true;
    }
    Ok(enviados)
}

/// Vuelve a enviar la convocatoria a los representantes del padrón (el mismo que se fijó al
/// convocar) y deja nuevas constancias. Sirve cuando un envío no llegó o se corrigió un
/// teléfono o un correo.
///
/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.convocar`; [`AppError::NoEncontrado`];
/// [`AppError::Conflicto`] si la reunión no está convocada ni en registro, o es una consulta
/// por escrito; [`AppError::Validacion`] si no se elige ningún canal.
pub async fn reenviar_convocatoria<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    id: ReunionId,
    envio: EnvioConvocatoriaOpciones<'_>,
) -> AppResult<ResultadoConvocatoria>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConvocar)?;
    if !envio.whatsapp && !envio.correo {
        return Err(AppError::Validacion("elija al menos un canal".into()));
    }
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let tz = zona_de(&mut tx).await?;
    let r = reunion_bloqueada(&mut tx, id).await?;
    if r.modalidad == Modalidad::Escrita
        || !matches!(
            r.estado,
            EstadoReunion::Convocada | EstadoReunion::EnRegistro
        )
    {
        return Err(AppError::Conflicto(
            "solo se reenvía la convocatoria de una reunión convocada que no se ha instalado"
                .into(),
        ));
    }
    let ficha = tx
        .ficha()
        .await?
        .ok_or(AppError::NoEncontrado("copropiedad"))?;
    let padron = tx.padron(id).await?;
    let mut representantes: Vec<_> = padron.iter().filter_map(|b| b.representante).collect();
    representantes.sort();
    representantes.dedup();
    let mut resultado = ResultadoConvocatoria {
        bienes_padron: u32::try_from(padron.len()).unwrap_or(u32::MAX),
        envios_whatsapp: 0,
        envios_correo: 0,
        sin_contacto: u32::try_from(padron.iter().filter(|b| b.representante.is_none()).count())
            .unwrap_or(u32::MAX),
        reunion: r.clone(),
    };
    let puntos = tx.puntos(id).await?;
    let aviso = Aviso::nuevo(&r, &ficha.nombre, tz, &puntos);
    // Los códigos de registro viajan en el correo de toda asamblea con registro (no la escrita).
    let codigos = if r.modalidad != Modalidad::Escrita {
        super::autorregistro::codigos_por_representante(&mut tx, id).await?
    } else {
        Vec::new()
    };
    for persona_id in representantes {
        let Some(persona) = tx.persona(persona_id).await? else {
            continue;
        };
        let suyos = codigos
            .iter()
            .find(|g| g.representante == Some(persona_id))
            .map(|g| g.bienes.as_slice())
            .unwrap_or_default();
        let enviados = enviar_convocatoria(
            &mut tx,
            ctx,
            &r,
            &aviso,
            Destinatario {
                persona: &persona,
                asistente: None,
                codigos: suyos,
            },
            envio,
        )
        .await?;
        resultado.sumar(enviados);
    }
    let detalle = DetalleAuditoria::vacio()
        .con("envios_whatsapp", resultado.envios_whatsapp)?
        .con("envios_buzon", resultado.envios_correo)?
        .con("sin_contacto", resultado.sin_contacto)?;
    tx.registrar(
        EventoAuditoria::ok(ACCION_REENVIAR, "reunion", id.as_uuid()).con_detalle(detalle),
    )
    .await?;
    tx.confirmar().await?;
    Ok(resultado)
}

/// Constancias de envío de la convocatoria, en el orden de los bienes (el menor código de cada
/// persona, en orden natural: `T1-1101` antes de `T1-11001`); quien no tiene bienes va al final.
///
/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.convocar`; [`AppError::NoEncontrado`].
pub async fn constancias_convocatoria<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    id: ReunionId,
) -> AppResult<Vec<EnvioConvocatoria>>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConvocar)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    reunion_de(&mut tx, id).await?;
    let mut envios = tx.envios_convocatoria(id).await?;
    ordenar_por_bienes(&mut envios);
    Ok(envios)
}

/// Orden de las constancias: por el menor código de bien de cada persona (orden natural).
/// Quien no tiene bienes va al final; el resto conserva el orden que traía (estable).
fn ordenar_por_bienes(envios: &mut [EnvioConvocatoria]) {
    envios.sort_by_cached_key(|e| {
        let primero = e.codigos_bienes.first();
        (
            primero.is_none(),
            primero.map(|c| domain::orden_natural::clave_natural(c)),
        )
    });
}

/// Un bien de quien abre su enlace personal, con lo que necesita para registrarse sin escribir
/// códigos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BienDeConvocatoria {
    /// Código del bien (`T1-1101`).
    pub codigo_bien: String,
    /// Código de registro vigente (el mismo que se le envió).
    pub codigo_registro: String,
    /// Estado de su último registro adelantado; `None` si no hay.
    pub registro: Option<EstadoAutorregistro>,
    /// Ya lo representa un asistente (lo registró la mesa o se aprobó su registro).
    pub representado: bool,
}

/// Lo que ve la persona al abrir su enlace personal (correo o WhatsApp).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReciboDeConvocatoria {
    /// La reunión convocada.
    pub reunion: Reunion,
    /// Nombre de la copropiedad que convoca.
    pub copropiedad: String,
    /// `None` mientras no confirme.
    pub recibido_en: Option<DateTime<Utc>>,
    /// Si todavía puede adelantar el registro.
    pub acepta_registro: bool,
    /// Los bienes que representa en el padrón. Vacío en una consulta por escrito.
    pub bienes: Vec<BienDeConvocatoria>,
}

async fn recibo_de<T: TxAsambleas>(tx: &mut T, token: &str) -> AppResult<ReciboDeConvocatoria> {
    let recibo = tx
        .recibo_por_token(&hash_token(token))
        .await?
        .ok_or(AppError::NoAutenticado)?;
    let reunion = reunion_de(tx, recibo.reunion_id).await?;
    let copropiedad = tx
        .ficha()
        .await?
        .ok_or(AppError::NoEncontrado("copropiedad"))?
        .nombre;
    let bienes = bienes_de_convocatoria(tx, reunion.id, recibo.persona_id).await?;
    Ok(ReciboDeConvocatoria {
        acepta_registro: super::autorregistro::acepta_autorregistro(&reunion),
        reunion,
        copropiedad,
        recibido_en: recibo.recibido_en,
        bienes,
    })
}

async fn bienes_de_convocatoria<T: TxAsambleas>(
    tx: &mut T,
    reunion: ReunionId,
    persona: domain::PersonaId,
) -> AppResult<Vec<BienDeConvocatoria>> {
    let suyos = super::autorregistro::codigos_por_representante(tx, reunion)
        .await?
        .into_iter()
        .find(|g| g.representante == Some(persona))
        .map(|g| g.bienes)
        .unwrap_or_default();
    if suyos.is_empty() {
        return Ok(Vec::new());
    }
    // Los autorregistros vienen del más reciente al más antiguo: el primero de cada bien manda.
    let registros = tx.autorregistros(reunion).await?;
    let asistentes = tx.asistentes(reunion).await?;
    Ok(suyos
        .into_iter()
        .map(|(codigo_bien, codigo_registro)| BienDeConvocatoria {
            registro: registros
                .iter()
                .find(|a| a.codigo_bien == codigo_bien)
                .map(|a| a.estado),
            representado: asistentes
                .iter()
                .any(|a| a.bienes.iter().any(|b| b.codigo == codigo_bien)),
            codigo_bien,
            codigo_registro,
        })
        .collect())
}

/// Datos que muestra el enlace de recibido (sin sesión: el token es la credencial).
///
/// # Errors
///
/// [`AppError::NoAutenticado`] si el token no existe; [`AppError::ModuloNoHabilitado`].
pub async fn ver_recibo_convocatoria<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    token: &str,
) -> AppResult<ReciboDeConvocatoria>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    let mut tx = abrir(unidad, reloj, ctx).await?;
    recibo_de(&mut tx, token).await
}

/// Confirma que la persona recibió la convocatoria (sin sesión: el token es la credencial).
/// Es idempotente: conserva la primera fecha y solo esa vez queda en la auditoría.
///
/// # Errors
///
/// [`AppError::NoAutenticado`] si el token no existe; [`AppError::ModuloNoHabilitado`].
pub async fn confirmar_recibo_convocatoria<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    token: &str,
) -> AppResult<ReciboDeConvocatoria>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let mut recibo = recibo_de(&mut tx, token).await?;
    if recibo.recibido_en.is_none() {
        tx.marcar_recibo(&hash_token(token), reloj.ahora()).await?;
        tx.registrar(EventoAuditoria::ok(
            ACCION_RECIBO,
            "reunion",
            recibo.reunion.id.as_uuid(),
        ))
        .await?;
        // Lo que quedó guardado (la base redondea a microsegundos), igual que en lo siguiente.
        recibo.recibido_en = tx
            .recibo_por_token(&hash_token(token))
            .await?
            .and_then(|r| r.recibido_en);
    }
    tx.confirmar().await?;
    Ok(recibo)
}

/// Abre el registro del día (la mesa empieza a registrar y el quórum corre en vivo). Con él sale
/// lo que estaba esperando: la confirmación de WhatsApp de quienes ya tienen celular y el aviso
/// por correo de los autorregistros aprobados (`url_web` es la dirección pública de la web).
///
/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.conducir`; [`AppError::NoEncontrado`];
/// [`AppError::Dominio`] si no está convocada.
pub async fn abrir_registro<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    id: ReunionId,
    url_web: Option<&str>,
) -> AppResult<Reunion>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConducir)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let mut r = reunion_bloqueada(&mut tx, id).await?;
    if r.modalidad == Modalidad::Escrita {
        return Err(AppError::Conflicto(
            "la consulta por escrito no tiene registro".into(),
        ));
    }
    transicionar(&mut r, EstadoReunion::EnRegistro, reloj.ahora())?;
    tx.actualizar_reunion(&r).await?;
    auditar_transicion(&mut tx, &r).await?;
    // Lo que esperaba al registro abierto: confirmaciones de WhatsApp y avisos de los registros
    // ya aprobados.
    super::autorregistro::enviar_pendientes_al_abrir(&mut tx, ctx, &r, url_web, reloj.ahora())
        .await?;
    tx.avisar_en_vivo(id).await?;
    tx.confirmar().await?;
    Ok(r)
}

/// Instala la reunión si hay quórum (art. 45; en segunda convocatoria o por derecho propio,
/// cualquier número plural) y deja la foto del quórum para el acta.
///
/// # Errors
///
/// [`AppError::SinPermiso`]; [`AppError::NoEncontrado`]; [`AppError::Dominio`] si no está en
/// registro; [`AppError::Conflicto`] si no hay quórum.
pub async fn instalar<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    id: ReunionId,
) -> AppResult<Reunion>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConducir)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let mut r = reunion_bloqueada(&mut tx, id).await?;
    let ahora = reloj.ahora();
    transicionar(&mut r, EstadoReunion::Instalada, ahora)?;
    let q = calcular_quorum(&mut tx, &r).await?;
    if !q.hay_quorum(r.convocatoria, r.configuracion.base_computo) {
        return Err(AppError::Conflicto(format!(
            "no hay quórum: {}% de los coeficientes y {} de {} bienes privados; puede convocar la segunda reunión (art. 41)",
            (q.coeficientes.fraccion() * rust_decimal::Decimal::ONE_HUNDRED).round_dp(2),
            q.unidades.representados,
            q.unidades.total
        )));
    }
    tomar_foto(&mut tx, &r, None, MomentoQuorum::Instalacion, q, ahora).await?;
    tx.actualizar_reunion(&r).await?;
    auditar_transicion(&mut tx, &r).await?;
    tx.avisar_en_vivo(id).await?;
    tx.confirmar().await?;
    Ok(r)
}

/// Suspende (receso) o reanuda la reunión.
///
/// # Errors
///
/// [`AppError::SinPermiso`]; [`AppError::NoEncontrado`]; [`AppError::Dominio`] si la
/// transición no es válida; [`AppError::Conflicto`] si hay preguntas abiertas al suspender.
pub async fn suspender_o_reanudar<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    id: ReunionId,
    suspender: bool,
) -> AppResult<Reunion>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConducir)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let mut r = reunion_bloqueada(&mut tx, id).await?;
    let hacia = if suspender {
        if tx
            .preguntas(id)
            .await?
            .iter()
            .any(|p| p.pregunta.estado == EstadoPregunta::Abierta)
        {
            return Err(AppError::Conflicto(
                "cierre las preguntas abiertas antes del receso".into(),
            ));
        }
        EstadoReunion::Suspendida
    } else {
        EstadoReunion::Instalada
    };
    transicionar(&mut r, hacia, reloj.ahora())?;
    tx.actualizar_reunion(&r).await?;
    auditar_transicion(&mut tx, &r).await?;
    tx.avisar_en_vivo(id).await?;
    tx.confirmar().await?;
    Ok(r)
}

/// Cierra la reunión: cierra las preguntas abiertas (con su escrutinio) y envía a cada
/// asistente con WhatsApp un único resumen de los resultados.
///
/// # Errors
///
/// [`AppError::SinPermiso`]; [`AppError::NoEncontrado`]; [`AppError::Dominio`] si la
/// transición no es válida.
pub async fn cerrar_reunion<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    id: ReunionId,
) -> AppResult<Reunion>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConducir)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let r = cerrar_reunion_en(&mut tx, reloj, ctx, id).await?;
    tx.confirmar().await?;
    Ok(r)
}

pub(crate) async fn cerrar_reunion_en<T: TxAsambleas>(
    tx: &mut T,
    reloj: &impl Reloj,
    ctx: &Contexto,
    id: ReunionId,
) -> AppResult<Reunion> {
    let mut r = reunion_bloqueada(tx, id).await?;
    let ahora = reloj.ahora();
    transicionar(&mut r, EstadoReunion::Cerrada, ahora)?;
    for p in tx.preguntas(id).await? {
        if p.pregunta.estado == EstadoPregunta::Abierta {
            cerrar_en(tx, reloj, ctx, &r, p.pregunta.id).await?;
        }
    }
    tx.actualizar_reunion(&r).await?;
    resumen_final(tx, &r).await?;
    auditar_transicion(tx, &r).await?;
    tx.avisar_en_vivo(id).await?;
    Ok(r)
}

/// Cancela la reunión (antes de instalarla).
///
/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.convocar`; [`AppError::NoEncontrado`];
/// [`AppError::Dominio`] si ya se instaló.
pub async fn cancelar<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    id: ReunionId,
    motivo: &str,
) -> AppResult<Reunion>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConvocar)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let mut r = reunion_bloqueada(&mut tx, id).await?;
    transicionar(&mut r, EstadoReunion::Cancelada, reloj.ahora())?;
    r.motivo_cancelacion = Some(texto("motivo", motivo, 500)?);
    tx.actualizar_reunion(&r).await?;
    auditar_transicion(&mut tx, &r).await?;
    tx.avisar_en_vivo(id).await?;
    tx.confirmar().await?;
    Ok(r)
}

/// Cuándo y dónde se reúne la segunda convocatoria: lo que la administración revisa (y puede
/// cambiar) antes de enviarla.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatosSegunda {
    /// Fecha y hora de la reunión.
    pub fecha_programada: DateTime<Utc>,
    /// Lugar de la reunión.
    pub lugar: Option<String>,
    /// Enlace de la videollamada.
    pub enlace_video: Option<String>,
}

/// La primera reunión debe estar en registro y sin quórum: solo entonces se convoca la segunda.
async fn primera_sin_quorum<T: TxAsambleas>(tx: &mut T, origen: ReunionId) -> AppResult<Reunion> {
    let primera = reunion_bloqueada(tx, origen).await?;
    if primera.convocatoria != Convocatoria::Primera || primera.estado != EstadoReunion::EnRegistro
    {
        return Err(AppError::Conflicto(
            "la segunda convocatoria sale de una reunión de primera convocatoria en registro"
                .into(),
        ));
    }
    let q = calcular_quorum(tx, &primera).await?;
    if q.hay_quorum(Convocatoria::Primera, primera.configuracion.base_computo) {
        return Err(AppError::Conflicto(
            "la reunión tiene quórum: instálela".into(),
        ));
    }
    Ok(primera)
}

/// Datos que la ley propone para la segunda reunión: el tercer día hábil siguiente a la primera,
/// a las 8:00 p. m. (art. 41), con el lugar y el enlace de la primera.
fn propuesta_segunda(primera: &Reunion, tz: Tz) -> AppResult<DatosSegunda> {
    let local = reunion::fecha_segunda_convocatoria(
        primera.fecha_programada.with_timezone(&tz).date_naive(),
    )
    .ok_or(DominioError::DatoInvalido {
        campo: "fecha_programada",
        regla: "fuera de rango",
    })?;
    let fecha = tz
        .from_local_datetime(&local)
        .earliest()
        .map(|f| f.with_timezone(&Utc))
        .ok_or(DominioError::DatoInvalido {
            campo: "fecha_programada",
            regla: "hora local inexistente",
        })?;
    Ok(DatosSegunda {
        fecha_programada: fecha,
        lugar: primera.lugar.clone(),
        enlace_video: primera.enlace_video.clone(),
    })
}

/// Lo que se propone para la segunda convocatoria, sin crear nada: la administración lo revisa
/// y, si quiere, lo cambia antes de enviarla con [`convocar_segunda`].
///
/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.convocar`; [`AppError::NoEncontrado`];
/// [`AppError::Conflicto`] si la reunión no es de primera convocatoria, no está en registro o
/// sí tiene quórum.
pub async fn proponer_segunda<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    origen: ReunionId,
) -> AppResult<DatosSegunda>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConvocar)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let tz = zona_de(&mut tx).await?;
    let primera = primera_sin_quorum(&mut tx, origen).await?;
    propuesta_segunda(&primera, tz)
}

/// Sin quórum en primera convocatoria: cancela la reunión y convoca la de segunda con el mismo
/// orden del día y las mismas preguntas, y envía la convocatoria. `datos` son los que revisó la
/// administración; sin ellos se usa la propuesta legal ([`proponer_segunda`]: tercer día hábil
/// siguiente a las 8:00 p. m., art. 41). La fecha elegida no tiene que ser la legal (se audita si
/// se cambió), pero no puede estar en el pasado ni antes de la primera reunión.
///
/// # Errors
///
/// [`AppError::SinPermiso`]; [`AppError::NoEncontrado`]; [`AppError::Conflicto`] si la
/// reunión no es de primera convocatoria, no está en registro o sí tiene quórum;
/// [`AppError::Validacion`] si la fecha es pasada o anterior a la primera, o el lugar o el
/// enlace no son válidos.
pub async fn convocar_segunda<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    origen: ReunionId,
    datos: Option<DatosSegunda>,
    envio: EnvioConvocatoriaOpciones<'_>,
) -> AppResult<ResultadoConvocatoria>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConvocar)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let tz = zona_de(&mut tx).await?;
    let mut primera = primera_sin_quorum(&mut tx, origen).await?;
    let ahora = reloj.ahora();
    let propuesta = propuesta_segunda(&primera, tz)?;
    let elegidos = datos.unwrap_or_else(|| propuesta.clone());
    if elegidos.fecha_programada <= ahora || elegidos.fecha_programada <= primera.fecha_programada {
        return Err(AppError::Validacion(
            "la segunda reunión debe ser después de la primera y en el futuro".into(),
        ));
    }
    let lugar = texto_opcional("lugar", elegidos.lugar.as_deref(), 300)?;
    let enlace_video = enlace_valido(elegidos.enlace_video.as_deref())?;
    let fecha = elegidos.fecha_programada;
    let fecha_legal = fecha == propuesta.fecha_programada;
    transicionar(&mut primera, EstadoReunion::Cancelada, ahora)?;
    primera.motivo_cancelacion = Some("sin quórum: se convoca segunda reunión (art. 41)".into());
    tx.actualizar_reunion(&primera).await?;
    auditar_transicion(&mut tx, &primera).await?;

    let segunda = Reunion {
        id: ReunionId::nuevo(),
        convocatoria: Convocatoria::Segunda,
        estado: EstadoReunion::Borrador,
        fecha_programada: fecha,
        lugar,
        enlace_video,
        reunion_origen_id: Some(origen),
        convocada_en: None,
        registro_abierto_en: None,
        registro_cerrado_en: None,
        registro_cerrado_por: None,
        instalada_en: None,
        cerrada_en: None,
        cancelada_en: None,
        motivo_cancelacion: None,
        creada_por: ctx.actor_id,
        creado_en: ahora,
        ..primera.clone()
    };
    tx.insertar_reunion(&segunda).await?;
    for p in tx.puntos(origen).await? {
        let nuevo = PuntoOrden {
            id: PuntoOrdenId::nuevo(),
            estado: EstadoPunto::Pendiente,
            iniciado_en: None,
            terminado_en: None,
            ..p
        };
        tx.guardar_punto(segunda.id, &nuevo, true).await?;
    }
    for d in tx.documentos(origen).await? {
        tx.agregar_documento(segunda.id, &d).await?;
    }
    super::votaciones::copiar_preguntas(&mut tx, origen, segunda.id).await?;
    tx.registrar(
        EventoAuditoria::ok(ACCION_CREAR, "reunion", segunda.id.as_uuid())
            .con_detalle(DetalleAuditoria::vacio().con("fecha_legal", fecha_legal)?),
    )
    .await?;
    let resultado = convocar_en(&mut tx, reloj, ctx, segunda.id, envio).await?;
    tx.avisar_en_vivo(origen).await?;
    tx.confirmar().await?;
    Ok(resultado)
}

#[cfg(test)]
mod tests_orden {
    use domain::PersonaId;

    use super::*;
    use crate::puertos::asambleas::CanalConvocatoria;

    fn envio(nombre: &str, codigos: &[&str]) -> EnvioConvocatoria {
        EnvioConvocatoria {
            persona_id: PersonaId::nuevo(),
            nombre: nombre.into(),
            codigos_bienes: codigos.iter().map(ToString::to_string).collect(),
            canal: CanalConvocatoria::Correo,
            estado_envio: "enviado".into(),
            acuse: None,
            enviado_en: None,
            recibido_en: None,
        }
    }

    #[test]
    fn las_constancias_van_por_codigo_de_bien_y_no_por_nombre() {
        let mut v = vec![
            envio("Zoila", &["T1-11001"]),
            envio("Abel", &["T1-1201", "T1-1202"]),
            envio("Sin bienes", &[]),
            envio("Mario", &["T1-1101"]),
            envio("Beto", &["A-3"]),
        ];

        ordenar_por_bienes(&mut v);

        let nombres: Vec<_> = v.iter().map(|e| e.nombre.as_str()).collect();
        assert_eq!(nombres, ["Beto", "Mario", "Abel", "Zoila", "Sin bienes"]);
    }
}
