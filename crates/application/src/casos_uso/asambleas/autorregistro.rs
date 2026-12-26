//! Código de registro y autorregistro de asistentes (ADR 0010): en toda asamblea con registro
//! —presencial, virtual o mixta—, para adelantar el registro y que la mesa solo valide.
//!
//! Al convocar se genera un **código de 4 dígitos por bien** (válido solo en esa asamblea). Quien
//! no pasa por la mesa abre la página pública de registro, escribe el inmueble, el código y sus
//! datos, y queda **pendiente**: la mesa compara lo que escribió con el representante del padrón
//! y lo aprueba (entonces nace el asistente y, con la asamblea abierta, se le envía la
//! confirmación de WhatsApp) o lo rechaza. Nada sale por ningún canal antes de que la mesa
//! valide **y** la asamblea esté abierta.
//!
//! **Quórum:** un autorregistro nunca cuenta mientras está pendiente ni por estar aprobado: la
//! persona cuenta desde que la mesa la registra presente (`en_sala`: siempre en una presencial,
//! a elección en una mixta) o, si es remota, desde que entra con su papeleta.
//!
//! Tres fallos seguidos con el código de un bien lo bloquean 15 minutos (los fallos se guardan
//! aunque la petición responda error).

use chrono::{DateTime, Utc};
use domain::{
    ArchivoId, AutorizacionRegistro, AutorregistroId, BienPrivadoId, DireccionCorreo,
    EstadoAutorregistro, EstadoReunion, FormaAsistencia, Modalidad, Permiso, ResultadoIntento,
    ReunionId, TenantId, importacion::Documento, registro_asamblea::digitos_codigo,
};

use super::{
    TxAsambleas, abrir,
    registro::{
        PersonaAsistente, PoderRecibido, RegistroAsistente, ResultadoRegistro, hash_token,
        normalizar_telefono, registrar_en,
    },
    reunion_bloqueada, reunion_de, texto, texto_opcional, zona_de,
};
use crate::{
    AppError, AppResult, Contexto,
    auditoria::{AccionAuditoria, DetalleAuditoria, EventoAuditoria},
    outbox::{EventoSaliente, MensajeOutbox, PrioridadSalida},
    puertos::{
        GeneradorActas, RegistroAuditoria, Reloj, RepositorioAsambleas, RepositorioCopropiedad,
        RepositorioPersonas, Transaccion, UnidadDeTrabajo,
        actas::{BienConCodigo, HojaCodigos, TarjetaCodigos},
        asambleas::{Autorregistro, AutorregistroNuevo, BienPadron, BienParaPadron, Reunion},
        correo::CorreoSaliente,
    },
    seguridad::{codigo_numerico_de, token_aleatorio},
};

pub(crate) const ACCION_AUTORREGISTRAR: AccionAuditoria =
    AccionAuditoria::new("asambleas.autorregistro.crear");
pub(crate) const ACCION_APROBAR: AccionAuditoria =
    AccionAuditoria::new("asambleas.autorregistro.aprobar");
pub(crate) const ACCION_RECHAZAR: AccionAuditoria =
    AccionAuditoria::new("asambleas.autorregistro.rechazar");
pub(crate) const ACCION_CORREGIR: AccionAuditoria =
    AccionAuditoria::new("asambleas.autorregistro.corregir");
pub(crate) const ACCION_CODIGOS: AccionAuditoria =
    AccionAuditoria::new("asambleas.codigos_registro.generar");

/// Dirección de la página de registro de una asamblea (`WEB_URL_PUBLICA` sin `/` final).
pub fn enlace_registro(url_web: &str, tenant: TenantId, reunion: ReunionId) -> String {
    format!(
        "{}/registro-asamblea/{}/{}",
        url_web.trim_end_matches('/'),
        tenant.as_uuid(),
        reunion.as_uuid()
    )
}

/// ¿La asamblea admite que la gente adelante su registro con el código de su inmueble? Todas
/// menos la consulta por escrito (no tiene registro). En una presencial adelantar el registro no
/// cuenta para el quórum: la mesa lo aprueba con la persona en la sala.
fn admite_autorregistro(r: &Reunion) -> bool {
    r.modalidad != Modalidad::Escrita
}

/// Estados en los que se puede enviar el autorregistro (desde la convocatoria hasta el cierre).
pub(super) fn acepta_autorregistro(r: &Reunion) -> bool {
    admite_autorregistro(r) && (r.estado == EstadoReunion::Convocada || r.estado.admite_registro())
}

// ---------------------------------------------------------------------------------------------
// Códigos
// ---------------------------------------------------------------------------------------------

/// Genera el código de cada bien del padrón (4 dígitos; 5 desde 10.000 bienes) y los guarda.
/// Devuelve los códigos para que la convocatoria los incluya.
pub(crate) async fn generar_codigos_en<T: TxAsambleas>(
    tx: &mut T,
    reunion: ReunionId,
    bienes: &[BienParaPadron],
) -> AppResult<Vec<(BienPrivadoId, String)>> {
    let digitos = u32::try_from(digitos_codigo(bienes.len())).unwrap_or(5);
    let codigos = bienes
        .iter()
        .map(|b| Ok((b.bien_privado_id, codigo_numerico_de(digitos)?)))
        .collect::<AppResult<Vec<_>>>()?;
    tx.fijar_codigos_registro(reunion, &codigos).await?;
    Ok(codigos)
}

/// Vuelve a generar todos los códigos de la asamblea (p. ej. si se filtraron). Los anteriores
/// dejan de valer; los autorregistros ya enviados se conservan.
///
/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.convocar`; [`AppError::NoEncontrado`];
/// [`AppError::Conflicto`] si la reunión no está convocada ni en registro.
pub async fn regenerar_codigos<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    reunion: ReunionId,
) -> AppResult<u32>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConvocar)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let r = reunion_de(&mut tx, reunion).await?;
    if !(r.estado == EstadoReunion::Convocada || r.estado.admite_registro()) {
        return Err(AppError::Conflicto(
            "los códigos solo se regeneran con la asamblea convocada o en registro".into(),
        ));
    }
    let padron = tx.padron(reunion).await?;
    let bienes: Vec<_> = padron
        .iter()
        .map(|b| BienParaPadron {
            bien_privado_id: b.bien_privado_id,
            coeficiente: b.coeficiente,
            representante: b.representante,
        })
        .collect();
    let codigos = generar_codigos_en(&mut tx, reunion, &bienes).await?;
    tx.registrar(
        EventoAuditoria::ok(ACCION_CODIGOS, "reunion", reunion.as_uuid())
            .con_detalle(DetalleAuditoria::vacio().con("bienes", codigos.len())?),
    )
    .await?;
    tx.confirmar().await?;
    Ok(u32::try_from(codigos.len()).unwrap_or(u32::MAX))
}

/// Los códigos de registro de los bienes de un mismo representante.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CodigosDeRepresentante {
    /// Representante del padrón; `None` agrupa los bienes sin representante.
    pub representante: Option<domain::PersonaId>,
    /// Código del bien y código de registro, en el orden del padrón.
    pub bienes: Vec<(String, String)>,
}

/// Códigos de los bienes de cada representante, con el código del bien, para imprimirlos o
/// ponerlos en el correo de la convocatoria.
pub(crate) async fn codigos_por_representante<T: TxAsambleas>(
    tx: &mut T,
    reunion: ReunionId,
) -> AppResult<Vec<CodigosDeRepresentante>> {
    let codigos = tx.codigos_registro(reunion).await?;
    let mut grupos: Vec<CodigosDeRepresentante> = Vec::new();
    for b in tx.padron(reunion).await? {
        let Some((_, c)) = codigos.iter().find(|(id, _)| *id == b.bien_privado_id) else {
            continue;
        };
        match grupos
            .iter_mut()
            .find(|g| g.representante == b.representante)
        {
            Some(g) => g.bienes.push((b.codigo, c.clone())),
            None => grupos.push(CodigosDeRepresentante {
                representante: b.representante,
                bienes: vec![(b.codigo, c.clone())],
            }),
        }
    }
    Ok(grupos)
}

/// PDF con una tarjeta por propietario y los códigos de registro de sus bienes, para recortar y
/// entregar a quien no tiene correo.
///
/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.convocar`; [`AppError::NoEncontrado`];
/// [`AppError::Conflicto`] si la reunión aún no se convocó.
pub async fn hoja_codigos<U>(
    unidad: &U,
    generador: &impl GeneradorActas,
    reloj: &impl Reloj,
    ctx: &Contexto,
    reunion: ReunionId,
    url_web: Option<&str>,
) -> AppResult<Vec<u8>>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasConvocar)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let r = reunion_de(&mut tx, reunion).await?;
    let grupos = codigos_por_representante(&mut tx, reunion).await?;
    if grupos.is_empty() {
        return Err(AppError::Conflicto(
            "la reunión no tiene códigos: se generan al convocar".into(),
        ));
    }
    let ficha = tx
        .ficha()
        .await?
        .ok_or(AppError::NoEncontrado("copropiedad"))?;
    let tz = zona_de(&mut tx).await?;
    let mut tarjetas = Vec::new();
    for CodigosDeRepresentante {
        representante,
        bienes,
    } in grupos
    {
        let propietario = match representante {
            Some(p) => tx
                .persona(p)
                .await?
                .map_or_else(|| "Sin representante".to_owned(), |x| x.nombre),
            None => "Sin representante".to_owned(),
        };
        tarjetas.push(TarjetaCodigos {
            propietario,
            bienes: bienes
                .into_iter()
                .map(|(bien, codigo)| BienConCodigo { bien, codigo })
                .collect(),
        });
    }
    tarjetas.sort_by(|a, b| {
        let primero = |t: &TarjetaCodigos| t.bienes.first().map(|x| x.bien.clone());
        match (primero(a), primero(b)) {
            (Some(x), Some(y)) => domain::orden_natural::comparar_codigos(&x, &y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }
    });
    let hoja = HojaCodigos {
        copropiedad: ficha.nombre,
        reunion: r.titulo.clone(),
        fecha: crate::puertos::actas::hora_local(r.fecha_programada, tz),
        enlace: url_web
            .map(|w| enlace_registro(w, ctx.tenant_id, reunion))
            .unwrap_or_default(),
        tarjetas,
    };
    tx.registrar(
        EventoAuditoria::ok(ACCION_CODIGOS, "reunion", reunion.as_uuid())
            .con_detalle(DetalleAuditoria::vacio().con("hoja_pdf", true)?),
    )
    .await?;
    tx.confirmar().await?;
    generador.hoja_codigos(&hoja).await
}

// ---------------------------------------------------------------------------------------------
// Página pública
// ---------------------------------------------------------------------------------------------

/// Lo que la página pública muestra de la asamblea antes de pedir los datos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FichaRegistroPublico {
    pub copropiedad: String,
    pub reunion: Reunion,
    /// Si todavía se puede enviar un autorregistro.
    pub acepta_registro: bool,
}

/// La asamblea de la página de registro (sin sesión).
///
/// # Errors
///
/// [`AppError::NoEncontrado`]; [`AppError::ModuloNoHabilitado`].
pub async fn ver_registro_publico<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    reunion: ReunionId,
) -> AppResult<FichaRegistroPublico>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let r = reunion_de(&mut tx, reunion).await?;
    // Una consulta por escrito o una reunión en borrador no se anuncia públicamente.
    if !admite_autorregistro(&r) || r.estado == EstadoReunion::Borrador {
        return Err(AppError::NoEncontrado("reunión"));
    }
    let ficha = tx
        .ficha()
        .await?
        .ok_or(AppError::NoEncontrado("copropiedad"))?;
    Ok(FichaRegistroPublico {
        copropiedad: ficha.nombre,
        acepta_registro: acepta_autorregistro(&r),
        reunion: r,
    })
}

/// Lo que la persona escribe en la página de registro.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SolicitudAutorregistro {
    pub reunion_id: ReunionId,
    /// Código del inmueble (`T1-1101`).
    pub codigo_bien: String,
    /// Código de registro que recibió con la convocatoria.
    pub codigo: String,
    pub nombre: String,
    pub documento: String,
    /// Celular. Con el correo, al menos uno de los dos.
    pub telefono: Option<String>,
    pub correo: Option<String>,
    /// Si irá al salón o se conectará. Obligatoria solo en una mixta; en las demás la fija la
    /// modalidad.
    pub asistencia: Option<FormaAsistencia>,
}

/// Nombre, documento y contacto ya validados y normalizados de quien se registra.
struct DatosPersonales {
    nombre: String,
    documento: String,
    telefono: Option<String>,
    correo: Option<String>,
}

impl DatosPersonales {
    /// Los mismos datos y reglas al registrarse que al corregirlos en la mesa.
    fn validar(
        nombre: &str,
        documento: &str,
        telefono: Option<&str>,
        correo: Option<&str>,
    ) -> AppResult<Self> {
        let nombre = texto("nombre", nombre, 120)?;
        let documento = Documento::new(documento)?.as_str().to_owned();
        let telefono = match telefono.map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => Some(normalizar_telefono(t)?.as_str().to_owned()),
            None => None,
        };
        let correo = match texto_opcional("correo", correo, 254)? {
            Some(c) => Some(DireccionCorreo::new(&c)?.as_str().to_owned()),
            None => None,
        };
        if telefono.is_none() && correo.is_none() {
            return Err(AppError::Validacion(
                "escriba un celular o un correo para contactarlo".into(),
            ));
        }
        Ok(Self {
            nombre,
            documento,
            telefono,
            correo,
        })
    }
}

/// Verificación del código de un bien. Si falla, quien llama debe **confirmar la transacción**
/// antes de devolver el error: los intentos fallidos tienen que quedar guardados.
enum Verificacion {
    Valido(BienPadron),
    Fallido(AppError),
}

fn codigo_invalido() -> AppError {
    AppError::Validacion("el inmueble o el código de registro no son válidos".into())
}

async fn verificar_codigo<T: TxAsambleas>(
    tx: &mut T,
    reunion: ReunionId,
    codigo_bien: &str,
    codigo: &str,
    ahora: DateTime<Utc>,
) -> AppResult<Verificacion> {
    // Mismo error si el inmueble no existe o el código no corresponde: no se revela cuál.
    let Some(bien) = tx.bien_de_padron_por_codigo(reunion, codigo_bien).await? else {
        return Ok(Verificacion::Fallido(codigo_invalido()));
    };
    let Some(estado) = tx.codigo_de_bien(reunion, bien.bien_privado_id).await? else {
        return Ok(Verificacion::Fallido(codigo_invalido()));
    };
    Ok(match estado.evaluar(codigo, ahora) {
        ResultadoIntento::Correcto => {
            if estado.intentos_fallidos > 0 || estado.bloqueado_hasta.is_some() {
                tx.guardar_intentos_codigo(reunion, bien.bien_privado_id, 0, None)
                    .await?;
            }
            Verificacion::Valido(bien)
        }
        ResultadoIntento::Bloqueado { .. } => Verificacion::Fallido(AppError::DemasiadosIntentos),
        ResultadoIntento::Incorrecto {
            intentos_fallidos,
            bloqueado_hasta,
        } => {
            tx.guardar_intentos_codigo(
                reunion,
                bien.bien_privado_id,
                intentos_fallidos,
                bloqueado_hasta,
            )
            .await?;
            Verificacion::Fallido(if bloqueado_hasta.is_some() {
                AppError::DemasiadosIntentos
            } else {
                codigo_invalido()
            })
        }
    })
}

/// Recibe el autorregistro de una persona (sin sesión: el código del bien es la credencial).
/// Queda pendiente hasta que la mesa lo valide; no envía nada.
///
/// # Errors
///
/// - [`AppError::Validacion`] si el inmueble o el código no son válidos (mismo mensaje para
///   ambos), o faltan datos (nombre, documento, celular o correo).
/// - [`AppError::Dominio`] si la asamblea es mixta y no dice cómo asistirá.
/// - [`AppError::DemasiadosIntentos`] con el bien bloqueado por tres fallos seguidos.
/// - [`AppError::Conflicto`] si la asamblea es una consulta por escrito, ya cerró, o el inmueble ya
///   tiene un registro.
pub async fn autorregistrar<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    s: SolicitudAutorregistro,
) -> AppResult<Autorregistro>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    let DatosPersonales {
        nombre,
        documento,
        telefono,
        correo,
    } = DatosPersonales::validar(
        &s.nombre,
        &s.documento,
        s.telefono.as_deref(),
        s.correo.as_deref(),
    )?;
    let ahora = reloj.ahora();
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let r = reunion_de(&mut tx, s.reunion_id).await?;
    if !acepta_autorregistro(&r) {
        return Err(AppError::Conflicto(
            "esta asamblea no recibe registros por este medio".into(),
        ));
    }
    let asistencia = FormaAsistencia::resolver(r.modalidad, s.asistencia)?;
    let bien = match verificar_codigo(&mut tx, r.id, &s.codigo_bien, &s.codigo, ahora).await? {
        Verificacion::Valido(b) => b,
        Verificacion::Fallido(e) => {
            tx.confirmar().await?;
            return Err(e);
        }
    };
    if tx.asistentes(r.id).await?.iter().any(|a| {
        a.bienes
            .iter()
            .any(|b| b.bien_privado_id == bien.bien_privado_id)
    }) || tx
        .autorregistro_vivo_de_bien(r.id, bien.bien_privado_id)
        .await?
        .is_some()
    {
        // Confirma el reinicio de los intentos que dejó el acierto.
        tx.confirmar().await?;
        return Err(AppError::Conflicto(
            "este inmueble ya tiene un registro: consulte su estado o hable con la mesa".into(),
        ));
    }
    let nuevo = AutorregistroNuevo {
        id: AutorregistroId::nuevo(),
        reunion_id: r.id,
        bien_privado_id: bien.bien_privado_id,
        nombre,
        documento,
        telefono,
        correo,
        asistencia,
        creado_en: ahora,
    };
    tx.insertar_autorregistro(&nuevo).await?;
    tx.registrar(
        EventoAuditoria::ok(ACCION_AUTORREGISTRAR, "autorregistro", nuevo.id.as_uuid())
            .con_detalle(
                DetalleAuditoria::vacio()
                    .con("reunion_id", r.id.as_uuid().to_string())?
                    .con("con_whatsapp", nuevo.telefono.is_some())?
                    .con("con_buzon", nuevo.correo.is_some())?
                    .con("asistencia", asistencia.as_str())?,
            ),
    )
    .await?;
    tx.avisar_en_vivo(r.id).await?;
    let guardado = tx
        .bloquear_autorregistro(nuevo.id)
        .await?
        .ok_or(AppError::NoEncontrado("autorregistro"))?;
    tx.confirmar().await?;
    Ok(guardado)
}

/// Estado de un autorregistro para quien lo envió.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EstadoRegistroPublico {
    pub estado: EstadoAutorregistro,
    /// Motivo con que la mesa lo rechazó.
    pub motivo: Option<String>,
    /// Papeleta virtual nueva, solo cuando está aprobado: reemplaza la anterior.
    pub token_papeleta: Option<String>,
}

/// Estado del registro de un inmueble (sin sesión: el código es la credencial). Si la mesa ya lo
/// aprobó entrega la papeleta virtual para entrar y votar.
///
/// # Errors
///
/// Los mismos de la verificación del código que [`autorregistrar`];
/// [`AppError::NoEncontrado`] si el inmueble no tiene registro.
pub async fn consultar_autorregistro<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    reunion: ReunionId,
    codigo_bien: &str,
    codigo: &str,
) -> AppResult<EstadoRegistroPublico>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    let ahora = reloj.ahora();
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let r = reunion_de(&mut tx, reunion).await?;
    if !admite_autorregistro(&r) {
        return Err(AppError::NoEncontrado("reunión"));
    }
    let bien = match verificar_codigo(&mut tx, r.id, codigo_bien, codigo, ahora).await? {
        Verificacion::Valido(b) => b,
        Verificacion::Fallido(e) => {
            tx.confirmar().await?;
            return Err(e);
        }
    };
    let ultimo = tx
        .autorregistros(r.id)
        .await?
        .into_iter()
        .find(|a| a.bien_privado_id == bien.bien_privado_id)
        .ok_or(AppError::NoEncontrado("registro del inmueble"))?;
    let token = match (ultimo.estado, ultimo.asistente_id) {
        (EstadoAutorregistro::Aprobado, Some(asistente)) => {
            let t = token_aleatorio()?;
            tx.fijar_token(asistente, &hash_token(&t)).await?;
            Some(t)
        }
        _ => None,
    };
    tx.confirmar().await?;
    Ok(EstadoRegistroPublico {
        estado: ultimo.estado,
        motivo: ultimo.motivo,
        token_papeleta: token,
    })
}

// ---------------------------------------------------------------------------------------------
// Mesa
// ---------------------------------------------------------------------------------------------

/// Autorregistro con lo que la mesa necesita para validarlo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilaAutorregistro {
    pub autorregistro: Autorregistro,
    /// Representante del bien en el padrón.
    pub representante_nombre: Option<String>,
    /// Documento del representante, solo sus cuatro últimos caracteres.
    pub representante_documento: Option<String>,
    /// El documento escrito es el del representante: entra como propietario; si no, como
    /// apoderado y la mesa debe tener el poder.
    pub documento_coincide: bool,
}

/// Autorregistros de la asamblea, los más recientes primero.
///
/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.registrar`; [`AppError::NoEncontrado`].
pub async fn listar_autorregistros<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    reunion: ReunionId,
) -> AppResult<Vec<FilaAutorregistro>>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasRegistrar)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    reunion_de(&mut tx, reunion).await?;
    let padron = tx.padron(reunion).await?;
    let mut filas = Vec::new();
    for a in tx.autorregistros(reunion).await? {
        let representante = padron
            .iter()
            .find(|b| b.bien_privado_id == a.bien_privado_id)
            .and_then(|b| b.representante);
        let persona = match representante {
            Some(p) => tx.persona(p).await?,
            None => None,
        };
        let documento_coincide = persona
            .as_ref()
            .and_then(|p| p.documento.as_ref())
            .is_some_and(|d| d.as_str() == a.documento);
        filas.push(FilaAutorregistro {
            representante_documento: persona
                .as_ref()
                .and_then(|p| p.documento.as_ref())
                .map(|d| domain::acceso::documento_enmascarado(d.as_str())),
            representante_nombre: persona.map(|p| p.nombre),
            documento_coincide,
            autorregistro: a,
        });
    }
    Ok(filas)
}

/// Lo que la mesa decide al aprobar un autorregistro.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AprobacionAutorregistro {
    /// Foto o PDF del poder, cuando la persona entra como apoderado.
    pub soporte: Option<ArchivoId>,
    /// El poder se entregó en físico o por WhatsApp: cumple la exigencia de soporte sin archivo
    /// y queda pendiente de verificar. Con `soporte` se ignora.
    pub soporte_aparte: bool,
    /// La persona está en la sala: se registra presente y cuenta para el quórum en este momento
    /// (no hay papeleta por entrar). En una presencial se asume siempre; en una mixta la mesa lo
    /// elige (quien se conecta sigue entrando con su papeleta); una virtual no tiene sala.
    pub en_sala: bool,
    /// Con el registro cerrado, quién autorizó que esta persona entre (asistente tardío); exige
    /// `asambleas.conducir`.
    pub autorizacion_tardio: Option<AutorizacionRegistro>,
}

/// Aprueba un autorregistro: crea al asistente (como propietario si el documento es el del
/// representante; si no, como apoderado, con el soporte del poder si la asamblea lo exige) y,
/// con la asamblea abierta, le envía la confirmación de WhatsApp y el aviso por correo. Con la
/// asamblea todavía convocada no sale nada: se envía al abrir el registro.
///
/// Un autorregistro pendiente o aprobado sin entrar nunca cuenta para el quórum: la persona
/// cuenta desde que la mesa la registra presente (`en_sala`, siempre en una presencial) o desde
/// que entra con su papeleta (remota). Con `en_sala` el registro debe estar abierto y no sale el
/// aviso de «entre a votar».
///
/// # Errors
///
/// - [`AppError::SinPermiso`] sin `asambleas.registrar`; [`AppError::NoEncontrado`].
/// - [`AppError::Dominio`] si ya estaba resuelto.
/// - [`AppError::Conflicto`] si el bien ya lo representa otro asistente, el apoderado supera
///   los límites o la persona está en la sala y el registro no está abierto;
///   [`AppError::Validacion`] si falta el soporte obligatorio del poder o se pide `en_sala` en
///   una asamblea virtual.
pub async fn aprobar_autorregistro<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    reunion: ReunionId,
    id: AutorregistroId,
    aprobacion: AprobacionAutorregistro,
    url_web: Option<&str>,
) -> AppResult<ResultadoRegistro>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasRegistrar)?;
    let ahora = reloj.ahora();
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let r = reunion_bloqueada(&mut tx, reunion).await?;
    let a = autorregistro_de(&mut tx, reunion, id).await?;
    let estado = a.estado.transicionar(EstadoAutorregistro::Aprobado)?;
    let abierta = r.estado.admite_registro();
    let en_sala = match r.modalidad {
        Modalidad::Presencial => true,
        Modalidad::Mixta => aprobacion.en_sala,
        _ if aprobacion.en_sala => {
            return Err(AppError::Validacion(
                "una asamblea virtual no tiene sala: la persona entra con su papeleta".into(),
            ));
        }
        _ => false,
    };
    if en_sala && !abierta {
        return Err(AppError::Conflicto(
            "abra el registro para aprobar a quien está en la sala: cuenta para el quórum al aprobarlo"
                .into(),
        ));
    }
    let representante = tx
        .padron(reunion)
        .await?
        .into_iter()
        .find(|b| b.bien_privado_id == a.bien_privado_id)
        .and_then(|b| b.representante);
    let persona = match representante {
        Some(p) => tx.persona(p).await?,
        None => None,
    };
    let es_propietario = persona
        .as_ref()
        .and_then(|p| p.documento.as_ref())
        .is_some_and(|d| d.as_str() == a.documento);
    let (persona_asistente, bienes_propios, poderes) = match persona {
        Some(p) if es_propietario => (
            PersonaAsistente::Existente(p.id),
            vec![a.bien_privado_id],
            Vec::new(),
        ),
        _ => (
            PersonaAsistente::Nueva {
                nombre: a.nombre.clone(),
                documento: Some(Documento::new(&a.documento)?),
            },
            Vec::new(),
            vec![PoderRecibido {
                bien_privado_id: a.bien_privado_id,
                soporte_archivo_id: aprobacion.soporte,
                soporte_aparte: aprobacion.soporte_aparte,
            }],
        ),
    };
    let resultado = registrar_en(
        &mut tx,
        reloj,
        ctx,
        RegistroAsistente {
            reunion_id: reunion,
            persona: persona_asistente,
            telefono: a.telefono.clone(),
            bienes_propios,
            poderes,
            rotulo: None,
            // Nada sale antes de abrir el registro: al abrirlo se envía lo pendiente.
            enviar_confirmacion: abierta,
            metodo: if en_sala {
                domain::MetodoRegistro::Mesa
            } else {
                domain::MetodoRegistro::Prerregistro
            },
            autorizacion_tardio: aprobacion.autorizacion_tardio,
        },
    )
    .await?;
    tx.resolver_autorregistro(
        id,
        estado,
        ctx.actor_id,
        ahora,
        Some(resultado.asistente.id),
        None,
    )
    .await?;
    if en_sala {
        // Ya está en la sala: no hay página donde «entrar» y nunca se le envía ese aviso.
        tx.marcar_autorregistro_notificado(id, ahora).await?;
    } else if abierta {
        avisar_aprobacion(&mut tx, ctx, &r, &a, url_web, ahora).await?;
    }
    tx.registrar(
        EventoAuditoria::ok(ACCION_APROBAR, "autorregistro", id.as_uuid()).con_detalle(
            DetalleAuditoria::vacio()
                .con("como_propietario", es_propietario)?
                .con("asamblea_abierta", abierta)?
                .con("en_sala", en_sala)?,
        ),
    )
    .await?;
    tx.avisar_en_vivo(reunion).await?;
    tx.confirmar().await?;
    Ok(resultado)
}

/// Datos que la mesa corrige de un autorregistro pendiente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorreccionAutorregistro {
    pub nombre: String,
    pub documento: String,
    /// Celular. Con el correo, al menos uno de los dos.
    pub telefono: Option<String>,
    pub correo: Option<String>,
}

/// Corrige desde la mesa los datos de un autorregistro **pendiente** (nombre, documento, celular
/// o correo mal escritos) antes de aprobarlo. Con el documento corregido, la aprobación vuelve a
/// compararlo con el representante del padrón. Un autorregistro ya resuelto no se edita: el
/// asistente que nació de él es un registro de la mesa.
///
/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.registrar`; [`AppError::NoEncontrado`];
/// [`AppError::Conflicto`] si ya estaba aprobado o rechazado; [`AppError::Validacion`] si falta
/// el nombre, el documento o un medio de contacto, o alguno no es válido.
pub async fn corregir_autorregistro<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    reunion: ReunionId,
    id: AutorregistroId,
    c: CorreccionAutorregistro,
) -> AppResult<()>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasRegistrar)?;
    let datos = DatosPersonales::validar(
        &c.nombre,
        &c.documento,
        c.telefono.as_deref(),
        c.correo.as_deref(),
    )?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let a = autorregistro_de(&mut tx, reunion, id).await?;
    if a.estado != EstadoAutorregistro::Pendiente {
        return Err(AppError::Conflicto(
            "solo se corrige un registro pendiente de validar".into(),
        ));
    }
    tx.corregir_autorregistro(
        id,
        &datos.nombre,
        &datos.documento,
        datos.telefono.as_deref(),
        datos.correo.as_deref(),
    )
    .await?;
    tx.registrar(
        EventoAuditoria::ok(ACCION_CORREGIR, "autorregistro", id.as_uuid()).con_detalle(
            DetalleAuditoria::vacio()
                .con("con_whatsapp", datos.telefono.is_some())?
                .con("con_buzon", datos.correo.is_some())?,
        ),
    )
    .await?;
    tx.avisar_en_vivo(reunion).await?;
    tx.confirmar().await
}

/// Rechaza un autorregistro pendiente: el bien queda libre para otro registro.
///
/// # Errors
///
/// [`AppError::SinPermiso`] sin `asambleas.registrar`; [`AppError::NoEncontrado`];
/// [`AppError::Dominio`] si ya estaba resuelto.
pub async fn rechazar_autorregistro<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    reunion: ReunionId,
    id: AutorregistroId,
    motivo: Option<&str>,
) -> AppResult<()>
where
    U: UnidadDeTrabajo,
    U::Transaccion: TxAsambleas,
{
    ctx.exigir(Permiso::AsambleasRegistrar)?;
    let motivo = texto_opcional("motivo", motivo, 300)?;
    let mut tx = abrir(unidad, reloj, ctx).await?;
    let a = autorregistro_de(&mut tx, reunion, id).await?;
    let estado = a.estado.transicionar(EstadoAutorregistro::Rechazado)?;
    tx.resolver_autorregistro(
        id,
        estado,
        ctx.actor_id,
        reloj.ahora(),
        None,
        motivo.as_deref(),
    )
    .await?;
    tx.registrar(EventoAuditoria::ok(
        ACCION_RECHAZAR,
        "autorregistro",
        id.as_uuid(),
    ))
    .await?;
    tx.avisar_en_vivo(reunion).await?;
    tx.confirmar().await?;
    Ok(())
}

async fn autorregistro_de<T: TxAsambleas>(
    tx: &mut T,
    reunion: ReunionId,
    id: AutorregistroId,
) -> AppResult<Autorregistro> {
    tx.bloquear_autorregistro(id)
        .await?
        .filter(|a| a.reunion_id == reunion)
        .ok_or(AppError::NoEncontrado("autorregistro"))
}

// ---------------------------------------------------------------------------------------------
// Avisos
// ---------------------------------------------------------------------------------------------

/// Correo de «su registro fue aprobado»: lleva la página donde consultar el estado y entrar.
/// Se envía una sola vez y solo con la asamblea abierta.
async fn avisar_aprobacion<T: TxAsambleas>(
    tx: &mut T,
    ctx: &Contexto,
    r: &Reunion,
    a: &Autorregistro,
    url_web: Option<&str>,
    ahora: DateTime<Utc>,
) -> AppResult<()> {
    let (Some(correo), Some(web)) = (&a.correo, url_web) else {
        return Ok(());
    };
    let Ok(para) = DireccionCorreo::new(correo) else {
        return Ok(());
    };
    let ficha = tx
        .ficha()
        .await?
        .ok_or(AppError::NoEncontrado("copropiedad"))?;
    let (texto, html) = super::correo::registro_aprobado(
        &ficha.nombre,
        r,
        &a.codigo_bien,
        &enlace_registro(web, ctx.tenant_id, r.id),
    );
    let evento = EventoSaliente {
        prioridad: PrioridadSalida::Confirmacion,
        mensaje: MensajeOutbox::Correo(CorreoSaliente {
            remitente: None,
            para,
            asunto: format!("Registro aprobado: {} — {}", r.titulo, ficha.nombre),
            texto,
            html: Some(html),
            adjuntos: Vec::new(),
        }),
    };
    tx.encolar_de_reunion(r.id, &evento).await?;
    tx.marcar_autorregistro_notificado(a.id, ahora).await?;
    Ok(())
}

/// Al abrir el registro sale lo que esperaba: la confirmación de WhatsApp de los asistentes que
/// ya tienen celular y no la han recibido, y el correo de los autorregistros aprobados.
pub(crate) async fn enviar_pendientes_al_abrir<T: TxAsambleas>(
    tx: &mut T,
    ctx: &Contexto,
    r: &Reunion,
    url_web: Option<&str>,
    ahora: DateTime<Utc>,
) -> AppResult<()> {
    for a in tx.asistentes(r.id).await? {
        if a.telefono.is_some()
            && a.whatsapp_confirmado_en.is_none()
            && a.confirmacion_outbox_id.is_none()
        {
            super::registro::enviar_confirmacion(tx, ctx, r, a.id).await?;
        }
    }
    for a in tx.autorregistros(r.id).await? {
        if a.estado == EstadoAutorregistro::Aprobado && !a.notificado {
            avisar_aprobacion(tx, ctx, r, &a, url_web, ahora).await?;
        }
    }
    Ok(())
}
