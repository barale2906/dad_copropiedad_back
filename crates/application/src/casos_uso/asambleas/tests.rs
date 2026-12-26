//! Pruebas de los casos de uso de asambleas con dobles en memoria.

use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, TimeZone, Timelike, Utc};
use domain::{
    ArchivoId, BienPrivadoId, Canal, CargoEleccion, ClaveIdempotencia, CodigoBienPrivado,
    CodigoRotulo, Coeficiente, ConjuntoPermisos, Convocatoria, CuentaId, Decision, DireccionCorreo,
    EfectoMora, EstadoPoder, EstadoReunion, MetodoRegistro, Modalidad, Modulo, MotivoSalida,
    OpcionId, Permiso, PersonaId, Porcentaje, PreguntaId, ReglaMayoria, ReunionId, Telefono,
    TenantId, TipoBienPrivado, TipoPersona, TipoPregunta, TipoReunion, TipoTitularidad, TipoVoto,
    TitularidadId, UsoBienPrivado,
};
use rust_decimal::{Decimal, dec};

use super::{
    registro::{
        FilaMesa, PersonaAsistente, PoderRecibido, RegistroAsistente, ResultadoRegistro,
        asignar_rotulo, asistentes_de_reunion, listar_poderes, reenviar_confirmacion,
        registrar_asistente, registrar_poder, registrar_reingreso, registrar_salida,
        votar_con_papeleta,
    },
    reuniones::{
        DatosPunto, DatosSegunda, EnvioConvocatoriaOpciones, NuevaReunion, abrir_registro,
        confirmar_recibo_convocatoria, constancias_convocatoria, convocar, convocar_segunda,
        crear_reunion, definir_enlace_video, eliminar_punto, guardar_punto, instalar,
        proponer_segunda, reenviar_convocatoria, reordenar_puntos, ver_recibo_convocatoria,
        ver_reunion,
    },
    votaciones::{
        DefinicionPregunta, NuevaOpcion, SolicitudVoto, Votante, abrir_pregunta, aplicar_eleccion,
        cerrar_pregunta, cerrar_vencidas, crear_pregunta, detalle_votos, emitir_voto,
        listar_preguntas, reordenar_preguntas,
    },
    whatsapp::{
        ResultadoAsamblea, ServiciosAsamblea, atender_mensaje_asamblea, id_voto, payload_confirmar,
    },
};
use crate::{
    AppError, AppResult, Contexto,
    outbox::MensajeOutbox,
    puertos::{
        RepositorioAsambleas, SesionesConversacion, Transaccion, UnidadDeTrabajo,
        asambleas::{
            AcuseEntrega, AsistenciaTelefono, ConfiguracionReunion, DirectorioAsambleas,
            PreguntaGuardada, Reunion,
        },
        copropiedades::{BienPrivado, CargoVigente, Persona, Titularidad},
        mensajeria::{ContenidoEntrante, ContenidoSaliente, MensajeEntrante, MensajeSaliente},
        reloj::RelojFijo,
        sesiones::{CierreTurno, SesionGuardada},
        unidad_trabajo::memoria::UnidadEnMemoria,
    },
};

/// Lunes 9 de noviembre de 2026, 08:00 en Bogotá.
fn ahora() -> DateTime<Utc> {
    domain::reserva::Tz::bogota()
        .with_ymd_and_hms(2026, 11, 9, 8, 0, 0)
        .single()
        .expect("fecha")
        .with_timezone(&Utc)
}

const COEFICIENTES: [Decimal; 5] = [dec!(0.30), dec!(0.25), dec!(0.20), dec!(0.15), dec!(0.10)];

struct Entorno {
    unidad: UnidadEnMemoria,
    ctx: Contexto,
    bienes: Vec<BienPrivadoId>,
    /// Representante de cada bien (con teléfono y cuenta).
    duenos: Vec<PersonaId>,
    cuentas: Vec<CuentaId>,
}

fn telefono(i: usize) -> String {
    format!("57300111000{i}")
}

fn entorno() -> Entorno {
    let unidad = UnidadEnMemoria::default();
    unidad.habilitar(Modulo::Asambleas);
    let mut bienes = Vec::new();
    let mut duenos = Vec::new();
    let mut cuentas = Vec::new();
    unidad.con_datos(|d| {
        for (i, coef) in COEFICIENTES.iter().enumerate() {
            let id = BienPrivadoId::nuevo();
            d.bienes.insert(
                id,
                BienPrivado {
                    id,
                    codigo: CodigoBienPrivado::new(&format!("T1-{}01", i + 1)).expect("código"),
                    tipo: TipoBienPrivado::Apartamento,
                    agrupacion_id: None,
                    numero: None,
                    piso: None,
                    area_privada_m2: None,
                    matricula_inmobiliaria: None,
                    cedula_catastral: None,
                    uso: UsoBienPrivado::Residencial,
                    activo: true,
                    bien_principal_id: None,
                    coeficiente: Some(Coeficiente::new(*coef).expect("coeficiente")),
                },
            );
            let persona = PersonaId::nuevo();
            let cuenta = CuentaId::nuevo();
            let mut p = Persona::basica(
                persona,
                TipoPersona::Natural,
                format!("Propietario {i}"),
                None,
            );
            p.telefono = Some(Telefono::new(&telefono(i)).expect("teléfono"));
            p.cuenta_id = Some(cuenta);
            d.personas.push(p);
            d.titularidades.push(Titularidad {
                id: TitularidadId::nuevo(),
                bien_privado_id: id,
                persona_id: persona,
                tipo: TipoTitularidad::Propietario,
                porcentaje: Porcentaje::new(dec!(100)).expect("porcentaje"),
                es_representante: true,
                vigente_desde: ahora() - Duration::days(400),
                vigente_hasta: None,
                soporte_archivo_id: None,
            });
            bienes.push(id);
            duenos.push(persona);
            cuentas.push(cuenta);
        }
        d.asambleas.linea = Some("PNID".into());
    });
    Entorno {
        unidad,
        ctx: Contexto::new(TenantId::nuevo()),
        bienes,
        duenos,
        cuentas,
    }
}

fn reloj() -> RelojFijo {
    RelojFijo(ahora())
}

fn nueva(modalidad: Modalidad, config: ConfiguracionReunion) -> NuevaReunion {
    NuevaReunion {
        titulo: "Asamblea ordinaria 2027".into(),
        tipo: TipoReunion::Ordinaria,
        convocatoria: Convocatoria::Primera,
        modalidad,
        fecha_programada: ahora() + Duration::days(20),
        lugar: Some("Salón comunal".into()),
        enlace_video: matches!(modalidad, Modalidad::Virtual | Modalidad::Mixta)
            .then(|| "https://meet.example/abc".into()),
        plazo_respuesta: None,
        configuracion: config,
    }
}

/// Reunión convocada y en registro.
async fn en_registro(e: &Entorno, config: ConfiguracionReunion) -> Reunion {
    en_registro_modalidad(e, Modalidad::Presencial, config).await
}

async fn en_registro_modalidad(
    e: &Entorno,
    modalidad: Modalidad,
    config: ConfiguracionReunion,
) -> Reunion {
    let r = crear_reunion(&e.unidad, &reloj(), &e.ctx, nueva(modalidad, config))
        .await
        .expect("crea");
    convocar(
        &e.unidad,
        &reloj(),
        &e.ctx,
        r.id,
        EnvioConvocatoriaOpciones::default(),
    )
    .await
    .expect("convoca");
    abrir_registro(&e.unidad, &reloj(), &e.ctx, r.id, None)
        .await
        .expect("registro")
}

fn registro(
    r: &Reunion,
    persona: PersonaId,
    propios: Vec<BienPrivadoId>,
    poderes: Vec<BienPrivadoId>,
) -> RegistroAsistente {
    RegistroAsistente {
        reunion_id: r.id,
        persona: PersonaAsistente::Existente(persona),
        telefono: None,
        bienes_propios: propios,
        poderes: poderes
            .into_iter()
            .map(|b| PoderRecibido {
                bien_privado_id: b,
                soporte_archivo_id: None,
                soporte_aparte: false,
            })
            .collect(),
        rotulo: None,
        enviar_confirmacion: true,
        metodo: MetodoRegistro::Mesa,
        autorizacion_tardio: None,
    }
}

async fn registrar(
    e: &Entorno,
    r: &Reunion,
    i: usize,
    poderes: &[usize],
) -> AppResult<ResultadoRegistro> {
    registrar_asistente(
        &e.unidad,
        &reloj(),
        &e.ctx,
        registro(
            r,
            e.duenos[i],
            vec![e.bienes[i]],
            poderes.iter().map(|p| e.bienes[*p]).collect(),
        ),
    )
    .await
}

fn si_no() -> DefinicionPregunta {
    DefinicionPregunta {
        enunciado: "¿Aprueba el presupuesto 2027?".into(),
        tipo: TipoPregunta::SiNo,
        tipo_voto: TipoVoto::Nominal,
        base_computo: None,
        regla_mayoria: ReglaMayoria::Simple,
        max_selecciones: 1,
        cupos: None,
        cargo: None,
        opciones: Vec::new(),
        punto_id: None,
        temporizador_segundos: None,
    }
}

async fn pregunta_abierta(e: &Entorno, r: &Reunion, d: DefinicionPregunta) -> PreguntaGuardada {
    let p = crear_pregunta(&e.unidad, &reloj(), &e.ctx, r.id, d)
        .await
        .expect("pregunta");
    abrir_pregunta(&e.unidad, &reloj(), &e.ctx, r.id, p.pregunta.id)
        .await
        .expect("abre")
}

fn voto(
    r: &Reunion,
    p: &PreguntaGuardada,
    asistente: domain::AsistenteId,
    opcion: usize,
    clave: &str,
) -> SolicitudVoto {
    SolicitudVoto {
        reunion_id: r.id,
        pregunta_id: p.pregunta.id,
        votante: Votante::Asistente(asistente),
        opciones: vec![p.pregunta.opciones[opcion].id],
        canal: Canal::Web,
        idempotency_key: ClaveIdempotencia::new(clave).expect("clave"),
        wamid: None,
        confirmar: true,
    }
}

fn participaciones(e: &Entorno, p: PreguntaId) -> Vec<domain::ParticipacionNueva> {
    e.unidad
        .datos()
        .asambleas
        .participaciones
        .into_iter()
        .filter(|x| x.pregunta_id == p)
        .collect()
}

fn textos_outbox(e: &Entorno) -> Vec<String> {
    e.unidad
        .outbox()
        .into_iter()
        .filter_map(|(_, ev)| match ev.mensaje {
            MensajeOutbox::WhatsApp(m) => match m.contenido {
                ContenidoSaliente::Texto { cuerpo } => Some(cuerpo),
                _ => None,
            },
            MensajeOutbox::Correo(_) | MensajeOutbox::Push(_) => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Convocatoria e instalación
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn convocar_toma_el_padron_y_deja_constancia_de_cada_envio() {
    let e = entorno();
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    let d = e.unidad.datos().asambleas;
    assert_eq!(d.padron.iter().filter(|(x, _)| *x == r.id).count(), 5);
    assert_eq!(
        d.envios.len(),
        5,
        "una plantilla por representante con WhatsApp"
    );
    assert!(e.unidad.outbox().iter().any(|(_, ev)| matches!(
        &ev.mensaje,
        MensajeOutbox::WhatsApp(m) if matches!(&m.contenido, ContenidoSaliente::Plantilla { nombre, .. } if nombre == "convocatoria_asamblea")
    )));
}

/// Crea una ordinaria presencial para dentro de `en` (con el orden del día estándar).
async fn borrador_con_punto(e: &Entorno, en: Duration) -> Reunion {
    let mut n = nueva(Modalidad::Presencial, ConfiguracionReunion::default());
    n.fecha_programada = ahora() + en;
    crear_reunion(&e.unidad, &reloj(), &e.ctx, n)
        .await
        .expect("crea")
}

#[tokio::test]
async fn convoca_una_ordinaria_con_horas_de_antelacion() {
    let e = entorno();
    let r = borrador_con_punto(&e, Duration::hours(3)).await;

    let c = convocar(
        &e.unidad,
        &reloj(),
        &e.ctx,
        r.id,
        EnvioConvocatoriaOpciones::default(),
    )
    .await
    .expect("convoca");

    assert_eq!(c.reunion.estado, EstadoReunion::Convocada);
}

#[tokio::test]
async fn no_convoca_una_reunion_con_fecha_pasada_ni_sin_orden_del_dia() {
    let e = entorno();
    let pasada = borrador_con_punto(&e, Duration::days(-2)).await;
    let err = convocar(
        &e.unidad,
        &reloj(),
        &e.ctx,
        pasada.id,
        EnvioConvocatoriaOpciones::default(),
    )
    .await;
    assert!(matches!(err, Err(AppError::Validacion(m)) if m.contains("ya pasó")));

    let r = crear_reunion(
        &e.unidad,
        &reloj(),
        &e.ctx,
        nueva(Modalidad::Presencial, ConfiguracionReunion::default()),
    )
    .await
    .expect("crea");
    let cargados = ver_reunion(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("ve")
        .puntos;
    for punto in cargados {
        eliminar_punto(&e.unidad, &reloj(), &e.ctx, r.id, punto.id)
            .await
            .expect("quita");
    }
    let err = convocar(
        &e.unidad,
        &reloj(),
        &e.ctx,
        r.id,
        EnvioConvocatoriaOpciones::default(),
    )
    .await;
    assert!(matches!(err, Err(AppError::Validacion(m)) if m.contains("orden del día")));
}

#[tokio::test]
async fn reenvia_la_convocatoria_a_los_representantes_del_padron() {
    let e = entorno();
    let r = borrador_con_punto(&e, Duration::days(1)).await;
    let envio = EnvioConvocatoriaOpciones::default();
    let antes = reenviar_convocatoria(&e.unidad, &reloj(), &e.ctx, r.id, envio).await;
    assert!(
        matches!(antes, Err(AppError::Conflicto(_))),
        "sin convocar no hay qué reenviar"
    );
    let primera = convocar(&e.unidad, &reloj(), &e.ctx, r.id, envio)
        .await
        .expect("convoca");

    let otra = reenviar_convocatoria(&e.unidad, &reloj(), &e.ctx, r.id, envio)
        .await
        .expect("reenvía");

    assert_eq!(otra.envios_whatsapp, primera.envios_whatsapp);
    assert_eq!(otra.envios_correo, primera.envios_correo);
    assert_eq!(otra.bienes_padron, primera.bienes_padron);
    let constancias = constancias_convocatoria(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("constancias");
    assert_eq!(
        constancias.len() as u32,
        2 * (primera.envios_whatsapp + primera.envios_correo)
    );
    assert!(
        constancias
            .iter()
            .all(|c| !c.codigos_bienes.is_empty() && c.codigos_bienes[0].starts_with("T1-")),
        "cada constancia identifica a la persona con los códigos de sus bienes"
    );
    let ninguno = EnvioConvocatoriaOpciones {
        whatsapp: false,
        correo: false,
        url_web: None,
    };
    let err = reenviar_convocatoria(&e.unidad, &reloj(), &e.ctx, r.id, ninguno).await;
    assert!(matches!(err, Err(AppError::Validacion(_))));
}

#[tokio::test]
async fn no_instala_sin_quorum_y_convoca_la_segunda_al_tercer_dia_habil() {
    let e = entorno();
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    registrar(&e, &r, 1, &[]).await.expect("registra 0.25");
    let err = instalar(&e.unidad, &reloj(), &e.ctx, r.id).await;
    assert!(matches!(err, Err(AppError::Conflicto(m)) if m.contains("no hay quórum")));

    let segunda = convocar_segunda(
        &e.unidad,
        &reloj(),
        &e.ctx,
        r.id,
        None,
        EnvioConvocatoriaOpciones::default(),
    )
    .await
    .expect("segunda");
    assert_eq!(segunda.reunion.convocatoria, Convocatoria::Segunda);
    assert_eq!(segunda.reunion.estado, EstadoReunion::Convocada);
    let local = segunda
        .reunion
        .fecha_programada
        .with_timezone(&domain::reserva::Tz::bogota());
    assert_eq!(local.hour(), 20, "a las 8:00 p. m. (art. 41)");
    let original = e
        .unidad
        .datos()
        .asambleas
        .reuniones
        .into_iter()
        .find(|x| x.id == r.id)
        .expect("primera");
    assert_eq!(original.estado, EstadoReunion::Cancelada);
}

#[tokio::test]
async fn instala_con_mas_de_la_mitad_y_toma_la_foto() {
    let e = entorno();
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    registrar(&e, &r, 0, &[1]).await.expect("0.30 + 0.25");
    let r = instalar(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("instala");
    assert_eq!(r.estado, EstadoReunion::Instalada);
    let fotos = e.unidad.datos().asambleas.fotos;
    assert_eq!(fotos.len(), 1);
    assert_eq!(fotos[0].1.quorum.coeficientes.representados, dec!(0.55));
    assert_eq!(fotos[0].1.quorum.unidades.representados, dec!(2));
}

// ---------------------------------------------------------------------------------------------
// Registro y poderes
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn un_bien_solo_esta_en_un_asistente_presente() {
    let e = entorno();
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    registrar(&e, &r, 0, &[])
        .await
        .expect("propietario de T1-101");
    // Otra persona intenta traer un poder de T1-101 mientras su dueño está presente.
    let err = registrar(&e, &r, 1, &[0]).await;
    assert!(matches!(err, Err(AppError::Conflicto(m)) if m.contains("T1-101")));
}

#[tokio::test]
async fn poder_respeta_el_maximo_y_los_cargos_prohibidos() {
    let e = entorno();
    let config = ConfiguracionReunion {
        max_bienes_apoderado: Some(1),
        ..ConfiguracionReunion::default()
    };
    let r = en_registro(&e, config).await;
    let err = registrar(&e, &r, 0, &[1, 2]).await;
    assert!(matches!(err, Err(AppError::Conflicto(m)) if m.contains("máximo 1")));

    e.unidad.con_datos(|d| {
        d.asambleas.cargos_vigentes.push(CargoVigente {
            rol: "administrador".into(),
            rol_nombre: "Administrador".into(),
            cuenta_id: e.cuentas[3],
            nombre: "Propietario 3".into(),
            organizacion: None,
            vigente_desde: ahora() - Duration::days(30),
        });
    });
    let err = registrar(&e, &r, 3, &[4]).await;
    assert!(matches!(err, Err(AppError::Conflicto(m)) if m.contains("no puede ser apoderado")));
}

#[tokio::test]
async fn soporte_del_poder_obligatorio_si_la_asamblea_lo_exige() {
    let e = entorno();
    let r = en_registro(
        &e,
        ConfiguracionReunion {
            exigir_soporte_poder: true,
            ..ConfiguracionReunion::default()
        },
    )
    .await;
    assert!(matches!(
        registrar(&e, &r, 0, &[1]).await,
        Err(AppError::Validacion(_))
    ));
    assert!(registrar(&e, &r, 0, &[]).await.is_ok());
}

#[tokio::test]
async fn el_soporte_entregado_aparte_cumple_la_exigencia_y_deja_el_poder_pendiente() {
    let e = entorno();
    let r = en_registro(
        &e,
        ConfiguracionReunion {
            exigir_soporte_poder: true,
            ..ConfiguracionReunion::default()
        },
    )
    .await;
    let mut reg = registro(&r, e.duenos[0], vec![e.bienes[0]], vec![e.bienes[1]]);
    reg.poderes[0].soporte_aparte = true;

    let res = registrar_asistente(&e.unidad, &reloj(), &e.ctx, reg)
        .await
        .expect("el poder con soporte aparte no frena el registro");

    assert_eq!(res.asistente.bienes.len(), 2);
    let poderes = listar_poderes(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("lista");
    assert_eq!(poderes.len(), 1);
    assert!(poderes[0].soporte_aparte);
    assert!(poderes[0].soporte_archivo_id.is_none());
    assert_eq!(poderes[0].estado, EstadoPoder::Pendiente);
}

#[tokio::test]
async fn con_archivo_adjunto_el_soporte_aparte_se_ignora() {
    let e = entorno();
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    let mut reg = registro(&r, e.duenos[0], vec![e.bienes[0]], vec![e.bienes[1]]);
    reg.poderes[0].soporte_archivo_id = Some(ArchivoId::nuevo());
    reg.poderes[0].soporte_aparte = true;
    registrar_asistente(&e.unidad, &reloj(), &e.ctx, reg)
        .await
        .expect("registra");

    let poderes = listar_poderes(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("lista");

    assert!(poderes[0].soporte_archivo_id.is_some());
    assert!(!poderes[0].soporte_aparte, "el archivo manda");
}

#[tokio::test]
async fn la_mesa_lista_primero_al_ultimo_que_se_registro_o_sumo_un_bien() {
    let e = entorno();
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    let en = |min: i64| RelojFijo(ahora() + Duration::minutes(min));
    let nombres = |lista: Vec<FilaMesa>| {
        lista
            .into_iter()
            .map(|f| f.asistente.id)
            .collect::<Vec<_>>()
    };
    let primero = registrar_asistente(
        &e.unidad,
        &en(1),
        &e.ctx,
        registro(&r, e.duenos[0], vec![e.bienes[0]], vec![]),
    )
    .await
    .expect("registra")
    .asistente
    .id;
    let segundo = registrar_asistente(
        &e.unidad,
        &en(2),
        &e.ctx,
        registro(&r, e.duenos[1], vec![e.bienes[1]], vec![]),
    )
    .await
    .expect("registra")
    .asistente
    .id;

    let lista = asistentes_de_reunion(&e.unidad, &en(3), &e.ctx, r.id)
        .await
        .expect("lista");
    assert_eq!(nombres(lista), vec![segundo, primero], "el último, primero");

    registrar_poder(
        &e.unidad,
        &en(4),
        &e.ctx,
        r.id,
        primero,
        PoderRecibido {
            bien_privado_id: e.bienes[2],
            soporte_archivo_id: None,
            soporte_aparte: false,
        },
    )
    .await
    .expect("suma un bien");

    let lista = asistentes_de_reunion(&e.unidad, &en(5), &e.ctx, r.id)
        .await
        .expect("lista");
    assert_eq!(
        nombres(lista),
        vec![primero, segundo],
        "quien suma un bien vuelve arriba"
    );
}

#[tokio::test]
async fn registro_en_mesa_envia_la_plantilla_de_confirmacion_y_entrega_la_papeleta() {
    let e = entorno();
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    let res = registrar(&e, &r, 0, &[1]).await.expect("registra");
    assert!(res.token_papeleta.is_some());
    assert!(res.asistente.presente);
    assert_eq!(res.asistente.linea_whatsapp.as_deref(), Some("PNID"));
    assert!(
        res.asistente.whatsapp_confirmado_en.is_none(),
        "confirma el asistente"
    );
    let plantilla = e
        .unidad
        .outbox()
        .into_iter()
        .find_map(|(_, ev)| match ev.mensaje {
            MensajeOutbox::WhatsApp(m) => match m.contenido {
                ContenidoSaliente::Plantilla {
                    nombre, botones, ..
                } if nombre == "confirmar_asistencia" => Some(botones),
                _ => None,
            },
            MensajeOutbox::Correo(_) | MensajeOutbox::Push(_) => None,
        });
    assert_eq!(
        plantilla,
        Some(vec![payload_confirmar(e.ctx.tenant_id, res.asistente.id)])
    );
}

// ---------------------------------------------------------------------------------------------
// Votación
// ---------------------------------------------------------------------------------------------

async fn instalada_con(
    e: &Entorno,
    config: ConfiguracionReunion,
) -> (Reunion, domain::AsistenteId) {
    let r = en_registro(e, config).await;
    let a = registrar(e, &r, 0, &[1, 2])
        .await
        .expect("apoderado de 3 bienes")
        .asistente
        .id;
    let r = instalar(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("instala");
    (r, a)
}

#[tokio::test]
async fn un_voto_del_apoderado_registra_una_participacion_por_cada_bien() {
    let e = entorno();
    let (r, a) = instalada_con(&e, ConfiguracionReunion::default()).await;
    let p = pregunta_abierta(&e, &r, si_no()).await;
    let res = emitir_voto(&e.unidad, &reloj(), &e.ctx, voto(&r, &p, a, 0, "k1"))
        .await
        .expect("vota");
    assert!(res.registrado);
    assert_eq!(res.bienes.len(), 3);
    let parts = participaciones(&e, p.pregunta.id);
    assert_eq!(parts.len(), 3);
    let suma: Decimal = parts.iter().map(|x| x.coeficiente.valor()).sum();
    assert_eq!(suma, dec!(0.75), "coeficientes copiados del padrón");
    assert_eq!(parts.iter().filter(|x| x.apoderado_id.is_some()).count(), 2);
    // La auditoría no guarda la opción (DetalleAuditoria lo rechazaría) y la confirmación
    // tampoco la menciona.
    assert!(textos_outbox(&e).iter().all(|t| !t.contains("«Sí»")));
}

#[tokio::test]
async fn reintento_con_la_misma_clave_devuelve_el_original_y_otra_clave_ya_voto() {
    let e = entorno();
    let (r, a) = instalada_con(&e, ConfiguracionReunion::default()).await;
    let p = pregunta_abierta(&e, &r, si_no()).await;
    emitir_voto(&e.unidad, &reloj(), &e.ctx, voto(&r, &p, a, 0, "k1"))
        .await
        .expect("vota");
    let reintento = emitir_voto(&e.unidad, &reloj(), &e.ctx, voto(&r, &p, a, 1, "k1"))
        .await
        .expect("reintento");
    assert!(!reintento.registrado);
    assert_eq!(participaciones(&e, p.pregunta.id).len(), 3);
    let err = emitir_voto(&e.unidad, &reloj(), &e.ctx, voto(&r, &p, a, 1, "k2")).await;
    assert!(matches!(err, Err(AppError::BienPrivadoYaVoto)));
}

#[tokio::test]
async fn al_cerrar_la_abstencion_son_los_asistentes_que_no_votaron() {
    let e = entorno();
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    let vota = registrar(&e, &r, 0, &[]).await.expect("registra");
    registrar(&e, &r, 1, &[]).await.expect("registra");
    registrar(&e, &r, 2, &[]).await.expect("registra");
    let r = instalar(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("instala");
    let p = pregunta_abierta(&e, &r, si_no()).await;
    assert_eq!(p.pregunta.opciones.len(), 2, "solo «Sí» y «No»");
    emitir_voto(
        &e.unidad,
        &reloj(),
        &e.ctx,
        voto(&r, &p, vota.asistente.id, 0, "k"),
    )
    .await
    .expect("vota");
    let cerrada = cerrar_pregunta(&e.unidad, &reloj(), &e.ctx, r.id, p.pregunta.id)
        .await
        .expect("cierra");
    let resultado = cerrada.resultado.expect("escrutinio");
    assert_eq!(resultado.opciones[0].votos.unidades, 1);
    assert_eq!(resultado.abstencion.conteo.unidades, 2);
    assert_eq!(
        resultado.abstencion.conteo.coeficiente,
        resultado.habilitados.coeficiente - resultado.votantes.coeficiente
    );
}

#[tokio::test]
async fn moroso_sin_voto_cuenta_para_el_quorum_pero_no_vota() {
    let e = entorno();
    let config = ConfiguracionReunion {
        efecto_mora: EfectoMora::SinVoto,
        ..ConfiguracionReunion::default()
    };
    let r = en_registro(&e, config).await;
    super::registro::fijar_morosos(&e.unidad, &reloj(), &e.ctx, r.id, &["t1-301".into()])
        .await
        .expect("morosos");
    let res = registrar(&e, &r, 0, &[1, 2]).await.expect("registra");
    assert!(res.avisos.iter().any(|a| a.contains("T1-301")));
    let r = instalar(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("instala");
    let q = super::quorum::quorum_actual(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("quórum");
    assert_eq!(
        q.coeficientes.representados,
        dec!(0.75),
        "el moroso cuenta para el quórum"
    );
    let p = pregunta_abierta(&e, &r, si_no()).await;
    let res = emitir_voto(
        &e.unidad,
        &reloj(),
        &e.ctx,
        voto(&r, &p, res.asistente.id, 0, "k"),
    )
    .await
    .expect("vota");
    assert_eq!(res.bienes.len(), 2, "con un moroso sin voto: 2 de 3");
    assert_eq!(res.omitidos, vec!["T1-301".to_owned()]);
}

#[tokio::test]
async fn moroso_sin_voto_ni_quorum_no_cuenta_para_el_quorum() {
    let e = entorno();
    let config = ConfiguracionReunion {
        efecto_mora: EfectoMora::SinVotoNiQuorum,
        ..ConfiguracionReunion::default()
    };
    let r = en_registro(&e, config).await;
    super::registro::fijar_morosos(&e.unidad, &reloj(), &e.ctx, r.id, &["T1-101".into()])
        .await
        .expect("morosos");
    registrar(&e, &r, 0, &[1])
        .await
        .expect("registra 0.30 moroso + 0.25");
    let err = instalar(&e.unidad, &reloj(), &e.ctx, r.id).await;
    assert!(
        matches!(err, Err(AppError::Conflicto(_))),
        "solo cuenta 0.25"
    );
}

#[tokio::test]
async fn retiro_saca_del_quorum_y_de_las_preguntas_siguientes_y_reingreso_habilita() {
    let e = entorno();
    let (r, a) = instalada_con(&e, ConfiguracionReunion::default()).await;
    let otro = registrar(&e, &r, 3, &[])
        .await
        .expect("registra")
        .asistente
        .id;
    registrar_salida(
        &e.unidad,
        &reloj(),
        &e.ctx,
        r.id,
        otro,
        MotivoSalida::SeRetiro,
        None,
    )
    .await
    .expect("sale");
    let q = super::quorum::quorum_actual(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("quórum");
    assert_eq!(q.coeficientes.representados, dec!(0.75));
    let p = pregunta_abierta(&e, &r, si_no()).await;
    let err = emitir_voto(&e.unidad, &reloj(), &e.ctx, voto(&r, &p, otro, 0, "x")).await;
    assert!(
        matches!(err, Err(AppError::NoInscrito)),
        "su rótulo o enlace ya no vota"
    );

    registrar_reingreso(&e.unidad, &reloj(), &e.ctx, r.id, otro, None)
        .await
        .expect("reingresa");
    let res = emitir_voto(&e.unidad, &reloj(), &e.ctx, voto(&r, &p, otro, 1, "y"))
        .await
        .expect("vota");
    assert_eq!(res.bienes, vec!["T1-401".to_owned()]);
    emitir_voto(&e.unidad, &reloj(), &e.ctx, voto(&r, &p, a, 0, "z"))
        .await
        .expect("vota");
}

#[tokio::test]
async fn pregunta_de_otra_reunion_no_existe_para_esta() {
    let e = entorno();
    let (r, a) = instalada_con(&e, ConfiguracionReunion::default()).await;
    let p = pregunta_abierta(&e, &r, si_no()).await;
    let mut s = voto(&r, &p, a, 0, "k");
    s.reunion_id = ReunionId::nuevo();
    assert!(matches!(
        emitir_voto(&e.unidad, &reloj(), &e.ctx, s).await,
        Err(AppError::NoEncontrado(_))
    ));
}

#[tokio::test]
async fn pregunta_cerrada_rechaza_el_voto_tardio_y_guarda_el_escrutinio() {
    let e = entorno();
    let (r, a) = instalada_con(&e, ConfiguracionReunion::default()).await;
    let p = pregunta_abierta(&e, &r, si_no()).await;
    emitir_voto(&e.unidad, &reloj(), &e.ctx, voto(&r, &p, a, 0, "k"))
        .await
        .expect("vota");
    let cerrada = cerrar_pregunta(&e.unidad, &reloj(), &e.ctx, r.id, p.pregunta.id)
        .await
        .expect("cierra");
    let escrutinio = cerrada.resultado.expect("escrutinio");
    assert_eq!(escrutinio.decision, Decision::Aprobada);
    assert_eq!(escrutinio.habilitados.coeficiente, dec!(0.75));
    let err = emitir_voto(&e.unidad, &reloj(), &e.ctx, voto(&r, &p, a, 1, "tarde")).await;
    assert!(matches!(
        err,
        Err(AppError::Dominio(domain::DominioError::PreguntaNoAbierta(
            _
        )))
    ));
}

#[tokio::test]
async fn temporizador_vencido_cierra_la_pregunta() {
    let e = entorno();
    let (r, _) = instalada_con(&e, ConfiguracionReunion::default()).await;
    let p = pregunta_abierta(
        &e,
        &r,
        DefinicionPregunta {
            temporizador_segundos: Some(60),
            ..si_no()
        },
    )
    .await;
    assert_eq!(
        cerrar_vencidas(&e.unidad, &reloj(), &e.ctx)
            .await
            .expect("aún no"),
        0
    );
    let despues = RelojFijo(ahora() + Duration::seconds(61));
    assert_eq!(
        cerrar_vencidas(&e.unidad, &despues, &e.ctx)
            .await
            .expect("cierra"),
        1
    );
    let guardada = e
        .unidad
        .datos()
        .asambleas
        .preguntas
        .into_iter()
        .find(|x| x.pregunta.id == p.pregunta.id)
        .expect("p");
    assert_eq!(guardada.pregunta.estado, domain::EstadoPregunta::Cerrada);
}

#[tokio::test]
async fn rotulo_vota_en_el_puesto_y_doble_escaneo_no_duplica() {
    let e = entorno();
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    let mut reg = registro(&r, e.duenos[0], vec![e.bienes[0]], vec![e.bienes[1]]);
    reg.rotulo = Some(CodigoRotulo::new("R-0001").expect("rótulo"));
    registrar_asistente(&e.unidad, &reloj(), &e.ctx, reg)
        .await
        .expect("registra");
    let r = instalar(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("instala");
    let p = pregunta_abierta(&e, &r, si_no()).await;
    let lectura = |clave: &str| SolicitudVoto {
        votante: Votante::Rotulo(CodigoRotulo::new("r-0001").expect("rótulo")),
        canal: Canal::Rotulo,
        ..voto(&r, &p, domain::AsistenteId::nuevo(), 0, clave)
    };
    // Sin permiso de operador no se registra.
    let sin_permiso = Contexto::de_cuenta(
        e.ctx.tenant_id,
        CuentaId::nuevo(),
        ConjuntoPermisos::vacio(),
    );
    assert!(matches!(
        emitir_voto(&e.unidad, &reloj(), &sin_permiso, lectura("a")).await,
        Err(AppError::SinPermiso(Permiso::AsambleasVotosRegistrar))
    ));
    emitir_voto(&e.unidad, &reloj(), &e.ctx, lectura("puesto-1"))
        .await
        .expect("primer puesto");
    let err = emitir_voto(&e.unidad, &reloj(), &e.ctx, lectura("puesto-2")).await;
    assert!(matches!(err, Err(AppError::BienPrivadoYaVoto)));
    assert_eq!(participaciones(&e, p.pregunta.id).len(), 2);
}

#[tokio::test]
async fn cambiar_el_rotulo_aunque_ya_voto_deja_el_codigo_anterior_y_el_nuevo_en_la_auditoria() {
    let e = entorno();
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    let mut reg = registro(&r, e.duenos[0], vec![e.bienes[0]], vec![e.bienes[1]]);
    reg.rotulo = Some(CodigoRotulo::new("R-0001").expect("rótulo"));
    let a = registrar_asistente(&e.unidad, &reloj(), &e.ctx, reg)
        .await
        .expect("registra")
        .asistente
        .id;
    let r = instalar(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("instala");
    let p = pregunta_abierta(&e, &r, si_no()).await;
    let lectura = |codigo: &str, clave: &str| SolicitudVoto {
        votante: Votante::Rotulo(CodigoRotulo::new(codigo).expect("rótulo")),
        canal: Canal::Rotulo,
        ..voto(&r, &p, a, 0, clave)
    };
    emitir_voto(&e.unidad, &reloj(), &e.ctx, lectura("R-0001", "puesto-1"))
        .await
        .expect("vota con el rótulo");

    let hora = reloj();
    let cambiar = |codigo: Option<&str>| {
        asignar_rotulo(
            &e.unidad,
            &hora,
            &e.ctx,
            r.id,
            a,
            codigo.map(|c| CodigoRotulo::new(c).expect("rótulo")),
        )
    };
    let cambiado = cambiar(Some("R-0002")).await.expect("cambia el rótulo");
    assert_eq!(
        cambiado.rotulo.as_ref().map(CodigoRotulo::as_str),
        Some("R-0002")
    );
    cambiar(None).await.expect("libera el rótulo");

    // El voto sigue siendo del asistente: el rótulo viejo ya no sirve y el nuevo no vota otra vez.
    assert!(matches!(
        emitir_voto(&e.unidad, &reloj(), &e.ctx, lectura("R-0001", "puesto-2")).await,
        Err(AppError::NoInscrito)
    ));
    assert_eq!(participaciones(&e, p.pregunta.id).len(), 2);

    let detalles: Vec<_> = e
        .unidad
        .confirmados()
        .into_iter()
        .filter(|(_, ev)| ev.accion.as_str() == "asambleas.rotulo.asignar")
        .map(|(_, ev)| ev.detalle.a_json())
        .collect();
    assert_eq!(
        detalles,
        vec![
            serde_json::json!({"rotulo_anterior": "R-0001", "rotulo_nuevo": "R-0002"}),
            serde_json::json!({"rotulo_anterior": "R-0002", "rotulo_nuevo": null}),
        ]
    );
}

#[tokio::test]
async fn registrar_con_rotulo_audita_el_codigo_que_se_entrego() {
    let e = entorno();
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    let mut reg = registro(&r, e.duenos[0], vec![e.bienes[0]], vec![]);
    reg.rotulo = Some(CodigoRotulo::new("r-0042").expect("rótulo"));
    registrar_asistente(&e.unidad, &reloj(), &e.ctx, reg)
        .await
        .expect("registra");
    let (_, ev) = e
        .unidad
        .confirmados()
        .into_iter()
        .rfind(|(_, ev)| ev.accion.as_str() == "asambleas.asistente.registrar")
        .expect("evento de registro");
    let d = ev.detalle.a_json();
    assert_eq!(d["rotulo_nuevo"], "R-0042");
    assert_eq!(d["rotulo_anterior"], serde_json::Value::Null);
}

#[tokio::test]
async fn reservado_exige_permiso_para_el_detalle_y_audita_cada_consulta() {
    let e = entorno();
    let (r, a) = instalada_con(&e, ConfiguracionReunion::default()).await;
    let p = pregunta_abierta(
        &e,
        &r,
        DefinicionPregunta {
            tipo_voto: TipoVoto::Reservado,
            ..si_no()
        },
    )
    .await;
    emitir_voto(&e.unidad, &reloj(), &e.ctx, voto(&r, &p, a, 0, "k"))
        .await
        .expect("vota");
    let ver = Contexto::de_cuenta(
        e.ctx.tenant_id,
        CuentaId::nuevo(),
        [Permiso::AsambleasVer].into_iter().collect(),
    );
    assert!(matches!(
        detalle_votos(&e.unidad, &reloj(), &ver, r.id, p.pregunta.id).await,
        Err(AppError::SinPermiso(Permiso::AsambleasVotosVerDetalle))
    ));
    let antes = e.unidad.confirmados().len();
    let detalle = detalle_votos(&e.unidad, &reloj(), &e.ctx, r.id, p.pregunta.id)
        .await
        .expect("detalle");
    assert_eq!(detalle.len(), 3);
    let eventos = e.unidad.confirmados();
    assert_eq!(eventos.len(), antes + 1);
    assert_eq!(
        eventos.last().expect("evento").1.accion.as_str(),
        "asambleas.detalle.consultar"
    );
}

#[tokio::test]
async fn eleccion_por_cociente_crea_los_roles_de_los_elegidos_con_cuenta() {
    let e = entorno();
    let (r, a) = instalada_con(&e, ConfiguracionReunion::default()).await;
    let b = registrar(&e, &r, 3, &[4])
        .await
        .expect("registra")
        .asistente
        .id;
    let sin_cuenta = PersonaId::nuevo();
    e.unidad.con_datos(|d| {
        d.personas.push(Persona::basica(
            sin_cuenta,
            TipoPersona::Natural,
            "Sin cuenta".into(),
            None,
        ));
    });
    let p = pregunta_abierta(
        &e,
        &r,
        DefinicionPregunta {
            enunciado: "Elección del consejo de administración".into(),
            tipo: TipoPregunta::Eleccion,
            cupos: Some(3),
            cargo: Some(CargoEleccion::Consejero),
            opciones: vec![
                NuevaOpcion {
                    texto: "Plancha 1".into(),
                    en_blanco: false,
                    candidatos: vec![e.duenos[0], e.duenos[1], sin_cuenta],
                },
                NuevaOpcion {
                    texto: "Plancha 2".into(),
                    en_blanco: false,
                    candidatos: vec![e.duenos[3], e.duenos[4]],
                },
            ],
            ..si_no()
        },
    )
    .await;
    // Plancha 1: 0.75; plancha 2: 0.25 → cociente 1/3: 2 y 0 por cociente; residuos 0.0833 y
    // 0.25 → el tercer cupo es de la plancha 2.
    emitir_voto(&e.unidad, &reloj(), &e.ctx, voto(&r, &p, a, 0, "a"))
        .await
        .expect("vota");
    emitir_voto(&e.unidad, &reloj(), &e.ctx, voto(&r, &p, b, 1, "b"))
        .await
        .expect("vota");
    cerrar_pregunta(&e.unidad, &reloj(), &e.ctx, r.id, p.pregunta.id)
        .await
        .expect("cierra");
    let elegidos = aplicar_eleccion(&e.unidad, &reloj(), &e.ctx, r.id, p.pregunta.id, None)
        .await
        .expect("aplica");
    assert_eq!(elegidos.len(), 3);
    assert_eq!(
        elegidos.iter().map(|x| x.persona_id).collect::<Vec<_>>(),
        vec![e.duenos[0], e.duenos[1], e.duenos[3]]
    );
    assert!(elegidos.iter().all(|x| x.rol_asignado));
    let asignaciones = e.unidad.datos().asignaciones;
    assert_eq!(
        asignaciones
            .iter()
            .filter(|(_, x)| x.origen == domain::OrigenAsignacion::Asamblea)
            .count(),
        3
    );
    assert!(matches!(
        aplicar_eleccion(&e.unidad, &reloj(), &e.ctx, r.id, p.pregunta.id, None).await,
        Err(AppError::Conflicto(_))
    ));
}

#[tokio::test]
async fn papeleta_virtual_ingresa_y_vota_por_web() {
    let e = entorno();
    let r = en_registro_modalidad(&e, Modalidad::Virtual, ConfiguracionReunion::default()).await;
    let mut reg = registro(&r, e.duenos[0], vec![e.bienes[0]], vec![e.bienes[1]]);
    reg.metodo = MetodoRegistro::Prerregistro;
    let res = registrar_asistente(&e.unidad, &reloj(), &e.ctx, reg)
        .await
        .expect("prerregistro");
    assert!(
        !res.asistente.presente,
        "el prerregistro no cuenta para el quórum"
    );
    let token = res.token_papeleta.expect("token");
    let enlace = async || {
        super::registro::ver_papeleta(&e.unidad, &reloj(), &e.ctx, &token)
            .await
            .expect("papeleta")
            .reunion
            .enlace_video
    };
    assert_eq!(
        enlace().await,
        None,
        "la videollamada se entrega al ingresar"
    );
    super::registro::ingresar_con_papeleta(&e.unidad, &reloj(), &e.ctx, &token)
        .await
        .expect("ingresa");
    assert_eq!(enlace().await.as_deref(), Some("https://meet.example/abc"));
    let r = instalar(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("instala con 0.55");
    let p = pregunta_abierta(&e, &r, si_no()).await;
    let resultado = votar_con_papeleta(
        &e.unidad,
        &reloj(),
        &e.ctx,
        &token,
        p.pregunta.id,
        vec![p.pregunta.opciones[0].id],
        ClaveIdempotencia::new("web-1").expect("clave"),
    )
    .await
    .expect("vota");
    assert_eq!(resultado.bienes.len(), 2);
    assert!(matches!(
        votar_con_papeleta(
            &e.unidad,
            &reloj(),
            &e.ctx,
            "token-falso",
            p.pregunta.id,
            vec![],
            ClaveIdempotencia::new("x").expect("clave")
        )
        .await,
        Err(AppError::NoAutenticado)
    ));
}

#[tokio::test]
async fn consulta_escrita_habilita_a_los_representantes_y_cierra_al_vencer() {
    let e = entorno();
    let mut n = nueva(Modalidad::Escrita, ConfiguracionReunion::default());
    n.fecha_programada = ahora();
    n.plazo_respuesta = Some(ahora() + Duration::days(20));
    let r = crear_reunion(&e.unidad, &reloj(), &e.ctx, n)
        .await
        .expect("crea");
    let p = crear_pregunta(&e.unidad, &reloj(), &e.ctx, r.id, si_no())
        .await
        .expect("pregunta");
    let c = convocar(
        &e.unidad,
        &reloj(),
        &e.ctx,
        r.id,
        EnvioConvocatoriaOpciones::default(),
    )
    .await
    .expect("convoca");
    assert_eq!(c.reunion.estado, EstadoReunion::Instalada);
    let d = e.unidad.datos().asambleas;
    assert_eq!(d.asistentes.len(), 5);
    let guardada = d
        .preguntas
        .iter()
        .find(|x| x.pregunta.id == p.pregunta.id)
        .expect("p");
    assert_eq!(guardada.pregunta.estado, domain::EstadoPregunta::Abierta);
    assert_eq!(guardada.cierra_en, r.plazo_respuesta);

    let despues = RelojFijo(ahora() + Duration::days(21));
    cerrar_vencidas(&e.unidad, &despues, &e.ctx)
        .await
        .expect("cierra");
    let r = e
        .unidad
        .datos()
        .asambleas
        .reuniones
        .into_iter()
        .find(|x| x.id == r.id)
        .expect("r");
    assert_eq!(r.estado, EstadoReunion::Cerrada);
}

#[tokio::test]
async fn vista_previa_del_acta_trae_el_detalle_nominal_y_la_advertencia_de_unidades() {
    let e = entorno();
    let (r, a) = instalada_con(&e, ConfiguracionReunion::default()).await;
    let p = pregunta_abierta(
        &e,
        &r,
        DefinicionPregunta {
            base_computo: Some(domain::BaseComputo::Unidades),
            ..si_no()
        },
    )
    .await;
    emitir_voto(&e.unidad, &reloj(), &e.ctx, voto(&r, &p, a, 0, "k"))
        .await
        .expect("vota");
    cerrar_pregunta(&e.unidad, &reloj(), &e.ctx, r.id, p.pregunta.id)
        .await
        .expect("cierra");
    let acta = super::acta::vista_previa_acta(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("acta");
    assert_eq!(acta.preguntas.len(), 1);
    assert_eq!(acta.preguntas[0].detalle.len(), 3);
    assert!(acta.advertencias.iter().any(|a| a.contains("unidades")));
    assert_eq!(acta.asistentes[0].poderes.len(), 2);
}

// ---------------------------------------------------------------------------------------------
// WhatsApp
// ---------------------------------------------------------------------------------------------

#[derive(Default, Clone)]
struct Sesiones(Arc<Mutex<Vec<String>>>);

impl SesionesConversacion for Sesiones {
    async fn ya_procesado(&self, wamid: &str) -> AppResult<bool> {
        Ok(self.0.lock().expect("mutex").iter().any(|w| w == wamid))
    }

    async fn marcar_procesado(&self, wamid: &str) -> AppResult<bool> {
        self.0.lock().expect("mutex").push(wamid.into());
        Ok(true)
    }

    async fn obtener(
        &self,
        _: &str,
        _: &str,
        _: DateTime<Utc>,
    ) -> AppResult<Option<SesionGuardada>> {
        Ok(None)
    }

    async fn cerrar_turno(&self, _: &CierreTurno) -> AppResult<bool> {
        Ok(true)
    }
}

struct Directorio(Vec<AsistenciaTelefono>);

impl DirectorioAsambleas for Directorio {
    async fn asistencias_por_telefono(&self, telefono: &str) -> AppResult<Vec<AsistenciaTelefono>> {
        Ok(self
            .0
            .iter()
            .filter(|_| !telefono.is_empty())
            .cloned()
            .collect())
    }

    async fn copropiedades_con_asambleas_pendientes(&self) -> AppResult<Vec<TenantId>> {
        Ok(Vec::new())
    }

    async fn registrar_acuse(&self, _: &AcuseEntrega) -> AppResult<()> {
        Ok(())
    }

    async fn actualizar_calidad_linea(&self, _: &str, _: bool, _: Option<&str>) -> AppResult<()> {
        Ok(())
    }
}

fn entrante(telefono: &str, wamid: &str, contenido: ContenidoEntrante) -> MensajeEntrante {
    MensajeEntrante {
        linea: "PNID".into(),
        telefono: telefono.into(),
        wamid: wamid.into(),
        recibido_en: ahora(),
        contenido,
    }
}

#[tokio::test]
async fn whatsapp_confirmar_vota_por_boton_y_el_reintento_de_meta_no_duplica() {
    let e = entorno();
    let (r, a) = instalada_con(&e, ConfiguracionReunion::default()).await;
    let p = pregunta_abierta(&e, &r, si_no()).await;
    let sesiones = Sesiones::default();
    let directorio = Directorio(Vec::new());
    let s = ServiciosAsamblea {
        unidad: &e.unidad,
        directorio: &directorio,
        sesiones: &sesiones,
        reloj: &reloj(),
    };
    let tel = telefono(0);
    // «Confirmar» de la plantilla: abre la ventana y le llegan las preguntas abiertas.
    let confirmar = entrante(
        &tel,
        "wamid.c",
        ContenidoEntrante::Respuesta {
            id: payload_confirmar(e.ctx.tenant_id, a),
            titulo: "Confirmar".into(),
        },
    );
    assert!(matches!(
        atender_mensaje_asamblea(&s, &confirmar)
            .await
            .expect("confirma"),
        ResultadoAsamblea::Atendido { respuestas: 2 }
    ));
    // Botón con la pregunta y la opción en el id.
    let boton = entrante(
        &tel,
        "wamid.v",
        ContenidoEntrante::Respuesta {
            id: id_voto(e.ctx.tenant_id, p.pregunta.id, p.pregunta.opciones[0].id, a),
            titulo: "1. Sí".into(),
        },
    );
    atender_mensaje_asamblea(&s, &boton).await.expect("vota");
    assert_eq!(
        atender_mensaje_asamblea(&s, &boton)
            .await
            .expect("reintento"),
        ResultadoAsamblea::Repetido
    );
    let parts = participaciones(&e, p.pregunta.id);
    assert_eq!(parts.len(), 3);
    assert!(
        parts
            .iter()
            .all(|x| x.canal == Canal::Whatsapp && x.wamid.as_deref() == Some("wamid.v"))
    );
    assert!(
        textos_outbox(&e)
            .iter()
            .any(|t| t.starts_with("✅ Voto registrado"))
    );

    // Desde otro teléfono el mismo botón no vota.
    let ajeno = entrante(
        &telefono(4),
        "wamid.x",
        ContenidoEntrante::Respuesta {
            id: id_voto(e.ctx.tenant_id, p.pregunta.id, p.pregunta.opciones[1].id, a),
            titulo: "2. No".into(),
        },
    );
    atender_mensaje_asamblea(&s, &ajeno)
        .await
        .expect("responde");
    assert_eq!(participaciones(&e, p.pregunta.id).len(), 3);
}

#[tokio::test]
async fn whatsapp_texto_libre_solo_con_una_pregunta_pendiente() {
    let e = entorno();
    let (r, a) = instalada_con(&e, ConfiguracionReunion::default()).await;
    let p1 = pregunta_abierta(&e, &r, si_no()).await;
    let p2 = pregunta_abierta(
        &e,
        &r,
        DefinicionPregunta {
            enunciado: "¿Aprueba la reforma?".into(),
            ..si_no()
        },
    )
    .await;
    let sesiones = Sesiones::default();
    let directorio = Directorio(vec![AsistenciaTelefono {
        tenant_id: e.ctx.tenant_id,
        copropiedad: "PH".into(),
        reunion_id: r.id,
        titulo: r.titulo.clone(),
        asistente_id: a,
        linea: Some("PNID".into()),
        confirmado: true,
    }]);
    let s = ServiciosAsamblea {
        unidad: &e.unidad,
        directorio: &directorio,
        sesiones: &sesiones,
        reloj: &reloj(),
    };
    let tel = telefono(0);
    // Dos pendientes: «sí» no vota; se reenvían las preguntas.
    let si = entrante(
        &tel,
        "wamid.1",
        ContenidoEntrante::Texto {
            cuerpo: "sí".into(),
        },
    );
    assert!(matches!(
        atender_mensaje_asamblea(&s, &si).await.expect("responde"),
        ResultadoAsamblea::Atendido { respuestas: 2 }
    ));
    assert!(participaciones(&e, p1.pregunta.id).is_empty());
    emitir_voto(&e.unidad, &reloj(), &e.ctx, voto(&r, &p1, a, 0, "web"))
        .await
        .expect("vota p1");
    // Ahora solo queda p2: «2» vota «No».
    let dos = entrante(
        &tel,
        "wamid.2",
        ContenidoEntrante::Texto { cuerpo: "2".into() },
    );
    atender_mensaje_asamblea(&s, &dos).await.expect("vota");
    let detalle = e.unidad.datos().asambleas.votos;
    assert!(
        detalle
            .iter()
            .filter(|v| v.pregunta_id == p2.pregunta.id)
            .all(|v| v.opcion_id == p2.pregunta.opciones[1].id)
    );
    assert_eq!(participaciones(&e, p2.pregunta.id).len(), 3);
    // «menú» va al chat de la copropiedad.
    let menu = entrante(
        &tel,
        "wamid.3",
        ContenidoEntrante::Texto {
            cuerpo: "menú".into(),
        },
    );
    assert_eq!(
        atender_mensaje_asamblea(&s, &menu)
            .await
            .expect("no aplica"),
        ResultadoAsamblea::NoAplica
    );
}

/// Varios asistentes (los dueños `0..n`) de la misma reunión instalada con el mismo celular, que
/// ya confirmaron WhatsApp: les llega cada pregunta que se abra.
async fn instalada_con_celular_compartido(
    e: &Entorno,
    s: &ServiciosAsamblea<'_, UnidadEnMemoria, Directorio, Sesiones, RelojFijo>,
    n: usize,
) -> (Reunion, Vec<domain::AsistenteId>) {
    let r = en_registro(e, ConfiguracionReunion::default()).await;
    let mut asistentes = Vec::new();
    for i in 0..n {
        let a = registrar(e, &r, i, &[])
            .await
            .expect("registra")
            .asistente
            .id;
        // El registro ya no admite repetir un celular; en lo registrado antes sí se repite.
        let mut tx = e.unidad.iniciar(&e.ctx).await.expect("tx");
        tx.actualizar_medios(a, Some(&telefono(0)), None, None, None)
            .await
            .expect("celular compartido");
        tx.confirmar().await.expect("confirma");
        tocar(
            s,
            &format!("wamid.confirma.{i}"),
            payload_confirmar(e.ctx.tenant_id, a),
        )
        .await;
        asistentes.push(a);
    }
    let r = instalar(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("instala");
    (r, asistentes)
}

/// Toca un botón desde el celular compartido (`telefono(0)`).
async fn tocar(
    s: &ServiciosAsamblea<'_, UnidadEnMemoria, Directorio, Sesiones, RelojFijo>,
    wamid: &str,
    id: String,
) -> ResultadoAsamblea {
    let contenido = ContenidoEntrante::Respuesta {
        id,
        titulo: "Botón".into(),
    };
    atender_mensaje_asamblea(s, &entrante(&telefono(0), wamid, contenido))
        .await
        .expect("atiende")
}

/// Mensajes de pregunta encolados: (cuerpo, ids de sus botones), en el orden de envío.
fn preguntas_enviadas(e: &Entorno) -> Vec<(String, Vec<String>)> {
    e.unidad
        .outbox()
        .into_iter()
        .filter_map(|(_, ev)| match ev.mensaje {
            MensajeOutbox::WhatsApp(MensajeSaliente {
                contenido: ContenidoSaliente::Botones { cuerpo, botones },
                ..
            }) => Some((cuerpo, botones.into_iter().map(|b| b.id).collect())),
            _ => None,
        })
        .collect()
}

/// Id del botón de la opción `opcion` en el último mensaje «Vota por: {codigo}».
fn boton_de(e: &Entorno, codigo: &str, opcion: usize) -> String {
    preguntas_enviadas(e)
        .into_iter()
        .rfind(|(cuerpo, _)| cuerpo.ends_with(&format!("Vota por: {codigo}")))
        .map(|(_, ids)| ids[opcion].clone())
        .expect("mensaje de la pregunta")
}

/// (bien, asistente) de cada participación, en el orden en que se votó.
fn quien_voto(e: &Entorno, p: &PreguntaGuardada) -> Vec<(BienPrivadoId, domain::AsistenteId)> {
    participaciones(e, p.pregunta.id)
        .into_iter()
        .map(|x| (x.bien_privado_id, x.asistente_id))
        .collect()
}

#[tokio::test]
async fn un_celular_ya_registrado_no_se_repite_y_el_inmueble_se_suma_a_ese_asistente() {
    let e = entorno();
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    let ana = registrar(&e, &r, 0, &[]).await.expect("registra").asistente;

    // El mismo celular, escrito sin indicativo, para el dueño de otro inmueble.
    let con_celular = |tel: &str| RegistroAsistente {
        telefono: Some(tel.into()),
        ..registro(&r, e.duenos[1], vec![e.bienes[1]], Vec::new())
    };
    let error = registrar_asistente(&e.unidad, &reloj(), &e.ctx, con_celular("3001110000"))
        .await
        .expect_err("celular en uso");
    assert!(
        matches!(&error, AppError::TelefonoEnUso(quien) if quien == "Propietario 0 (T1-101)"),
        "{error:?}"
    );
    assert_eq!(
        e.unidad.datos().asambleas.asistentes.len(),
        1,
        "nada quedó a medias"
    );

    // Lo que ofrece la mesa: el inmueble se suma, con poder, a quien ya tiene el celular.
    let poder = PoderRecibido {
        bien_privado_id: e.bienes[1],
        soporte_archivo_id: None,
        soporte_aparte: false,
    };
    let ana = registrar_poder(&e.unidad, &reloj(), &e.ctx, r.id, ana.id, poder)
        .await
        .expect("suma el inmueble");
    assert_eq!(ana.bienes.len(), 2);
}

#[tokio::test]
async fn el_celular_del_censo_tampoco_se_repite_y_con_otro_numero_si_se_registra() {
    let e = entorno();
    e.unidad.con_datos(|d| {
        d.personas[1].telefono = Some(Telefono::new(&telefono(0)).expect("teléfono"));
    });
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    registrar(&e, &r, 0, &[]).await.expect("registra");
    assert!(matches!(
        registrar(&e, &r, 1, &[]).await,
        Err(AppError::TelefonoEnUso(_))
    ));
    let otro = RegistroAsistente {
        telefono: Some(telefono(9)),
        ..registro(&r, e.duenos[1], vec![e.bienes[1]], Vec::new())
    };
    let beto = registrar_asistente(&e.unidad, &reloj(), &e.ctx, otro)
        .await
        .expect("otro celular")
        .asistente;

    let reloj = reloj();
    // Cambiarle después el número por el que ya está en uso tampoco se admite.
    let cambio = |tel: &'static str| {
        reenviar_confirmacion(&e.unidad, &reloj, &e.ctx, r.id, beto.id, Some(tel))
    };
    assert!(matches!(
        cambio("3001110000").await,
        Err(AppError::TelefonoEnUso(_))
    ));
    cambio("3001110009").await.expect("el suyo sí");
}

#[tokio::test]
async fn el_mismo_celular_sirve_en_otra_asamblea() {
    let e = entorno();
    for _ in 0..2 {
        let r = en_registro(&e, ConfiguracionReunion::default()).await;
        registrar(&e, &r, 0, &[]).await.expect("registra");
    }
}

#[tokio::test]
async fn sumar_un_bien_propio_sin_indicar_celular_conserva_el_confirmado() {
    let e = entorno();
    e.unidad
        .con_datos(|d| d.titularidades[1].persona_id = e.duenos[0]);
    let (sesiones, directorio, reloj) = (Sesiones::default(), Directorio(Vec::new()), reloj());
    let s = ServiciosAsamblea {
        unidad: &e.unidad,
        directorio: &directorio,
        sesiones: &sesiones,
        reloj: &reloj,
    };
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    // Se registró con un celular distinto al del censo y confirmó desde él.
    e.unidad.con_datos(|d| {
        d.personas[0].telefono = Some(Telefono::new(&telefono(7)).expect("teléfono"));
    });
    let datos = RegistroAsistente {
        telefono: Some(telefono(0)),
        ..registro(&r, e.duenos[0], vec![e.bienes[0]], Vec::new())
    };
    let a = registrar_asistente(&e.unidad, &reloj, &e.ctx, datos)
        .await
        .expect("registra")
        .asistente
        .id;
    tocar(&s, "wamid.c", payload_confirmar(e.ctx.tenant_id, a)).await;

    let mas = RegistroAsistente {
        enviar_confirmacion: false,
        ..registro(&r, e.duenos[0], vec![e.bienes[1]], Vec::new())
    };
    let a = registrar_asistente(&e.unidad, &reloj, &e.ctx, mas)
        .await
        .expect("suma")
        .asistente;
    assert_eq!(a.bienes.len(), 2);
    assert_eq!(a.telefono, Some(telefono(0)));
    assert!(a.whatsapp_confirmado_en.is_some());
}

#[tokio::test]
async fn con_celular_compartido_cada_boton_vota_por_su_inmueble() {
    let e = entorno();
    let (sesiones, directorio, reloj) = (Sesiones::default(), Directorio(Vec::new()), reloj());
    let s = ServiciosAsamblea {
        unidad: &e.unidad,
        directorio: &directorio,
        sesiones: &sesiones,
        reloj: &reloj,
    };
    let (r, a) = instalada_con_celular_compartido(&e, &s, 3).await;
    let p = pregunta_abierta(&e, &r, si_no()).await;

    // En un orden distinto al de registro.
    let mut esperado = Vec::new();
    for (i, codigo, opcion) in [(2, "T1-301", 0), (0, "T1-101", 1), (1, "T1-201", 0)] {
        let boton = boton_de(&e, codigo, opcion);
        let wamid = format!("wamid.{codigo}");
        assert_eq!(
            tocar(&s, &wamid, boton.clone()).await,
            ResultadoAsamblea::Atendido { respuestas: 1 }
        );
        esperado.push((e.bienes[i], a[i]));
        assert_eq!(quien_voto(&e, &p), esperado, "votó {codigo}");
        // Reintento de Meta, aun si no alcanzó a marcarse como procesado.
        assert_eq!(
            tocar(&s, &wamid, boton.clone()).await,
            ResultadoAsamblea::Repetido
        );
        sesiones.0.lock().expect("mutex").clear();
        assert_eq!(
            tocar(&s, &wamid, boton).await,
            ResultadoAsamblea::Atendido { respuestas: 0 }
        );
        assert_eq!(quien_voto(&e, &p), esperado, "el reintento no duplica");
    }
    // Cada inmueble quedó con la opción de su propio botón.
    let votos = e.unidad.datos().asambleas.votos;
    let del_no = votos
        .iter()
        .filter(|v| v.opcion_id == p.pregunta.opciones[1].id)
        .count();
    assert_eq!((votos.len(), del_no), (3, 1));
}

#[tokio::test]
async fn con_celular_compartido_el_texto_libre_vota_por_el_unico_pendiente() {
    let e = entorno();
    let (sesiones, reloj) = (Sesiones::default(), reloj());
    let sin_directorio = Directorio(Vec::new());
    let mut s = ServiciosAsamblea {
        unidad: &e.unidad,
        directorio: &sin_directorio,
        sesiones: &sesiones,
        reloj: &reloj,
    };
    let (r, a) = instalada_con_celular_compartido(&e, &s, 3).await;
    let p = pregunta_abierta(&e, &r, si_no()).await;
    let directorio = Directorio(
        a.iter()
            .map(|asistente| AsistenciaTelefono {
                tenant_id: e.ctx.tenant_id,
                copropiedad: "PH".into(),
                reunion_id: r.id,
                titulo: r.titulo.clone(),
                asistente_id: *asistente,
                linea: Some("PNID".into()),
                confirmado: true,
            })
            .collect(),
    );
    s.directorio = &directorio;
    for i in [0, 1] {
        emitir_voto(
            &e.unidad,
            &reloj,
            &e.ctx,
            voto(&r, &p, a[i], 0, &format!("web-{i}")),
        )
        .await
        .expect("vota por la web");
    }
    let si = ContenidoEntrante::Texto {
        cuerpo: "sí".into(),
    };
    atender_mensaje_asamblea(&s, &entrante(&telefono(0), "wamid.si", si))
        .await
        .expect("vota");
    assert_eq!(
        quien_voto(&e, &p),
        vec![
            (e.bienes[0], a[0]),
            (e.bienes[1], a[1]),
            (e.bienes[2], a[2])
        ]
    );
}

/// Botón con el formato anterior, sin asistente (los que ya estaban en los chats).
fn boton_anterior(e: &Entorno, p: &PreguntaGuardada, opcion: usize) -> String {
    format!(
        "vt:{}:{}:{}",
        e.ctx.tenant_id, p.pregunta.id, p.pregunta.opciones[opcion].id
    )
}

#[tokio::test]
async fn el_boton_no_vota_por_un_asistente_de_otro_telefono_ni_de_otra_reunion() {
    let e = entorno();
    let (sesiones, directorio, reloj) = (Sesiones::default(), Directorio(Vec::new()), reloj());
    let s = ServiciosAsamblea {
        unidad: &e.unidad,
        directorio: &directorio,
        sesiones: &sesiones,
        reloj: &reloj,
    };
    let (r, _) = instalada_con_celular_compartido(&e, &s, 2).await;
    // Presente en la misma reunión, con su propio teléfono.
    let ajeno = registrar(&e, &r, 3, &[])
        .await
        .expect("registra")
        .asistente
        .id;
    let p = pregunta_abierta(&e, &r, si_no()).await;
    // El mismo teléfono, en otra reunión de la copropiedad.
    let otra = en_registro(&e, ConfiguracionReunion::default()).await;
    let de_otra = registrar(&e, &otra, 0, &[])
        .await
        .expect("registra")
        .asistente
        .id;

    for (wamid, asistente) in [("wamid.ajeno", ajeno), ("wamid.otra", de_otra)] {
        let id = id_voto(
            e.ctx.tenant_id,
            p.pregunta.id,
            p.pregunta.opciones[0].id,
            asistente,
        );
        tocar(&s, wamid, id).await;
        assert_eq!(quien_voto(&e, &p), vec![], "{wamid} no vota");
        assert!(
            textos_outbox(&e)
                .last()
                .is_some_and(|t| t.starts_with("Este número no está registrado"))
        );
    }
}

#[tokio::test]
async fn el_boton_anterior_vota_si_el_telefono_es_de_un_solo_asistente() {
    let e = entorno();
    let (sesiones, directorio, reloj) = (Sesiones::default(), Directorio(Vec::new()), reloj());
    let s = ServiciosAsamblea {
        unidad: &e.unidad,
        directorio: &directorio,
        sesiones: &sesiones,
        reloj: &reloj,
    };
    let (r, a) = instalada_con(&e, ConfiguracionReunion::default()).await;
    let p = pregunta_abierta(&e, &r, si_no()).await;
    tocar(&s, "wamid.anterior", boton_anterior(&e, &p, 0)).await;
    let votaron = quien_voto(&e, &p);
    assert_eq!(votaron.len(), 3);
    assert!(votaron.iter().all(|(_, asistente)| *asistente == a));
}

#[tokio::test]
async fn el_boton_anterior_con_celular_compartido_no_vota_y_reenvia_solo_lo_pendiente() {
    let e = entorno();
    let (sesiones, directorio, reloj) = (Sesiones::default(), Directorio(Vec::new()), reloj());
    let s = ServiciosAsamblea {
        unidad: &e.unidad,
        directorio: &directorio,
        sesiones: &sesiones,
        reloj: &reloj,
    };
    let (r, a) = instalada_con_celular_compartido(&e, &s, 4).await;
    let p = pregunta_abierta(&e, &r, si_no()).await;
    let anterior = boton_anterior(&e, &p, 0);
    // El primero ya votó y el cuarto se retiró: faltan el segundo y el tercero.
    tocar(&s, "wamid.0", boton_de(&e, "T1-101", 0)).await;
    registrar_salida(
        &e.unidad,
        &reloj,
        &e.ctx,
        r.id,
        a[3],
        MotivoSalida::SeRetiro,
        None,
    )
    .await
    .expect("sale");
    let antes = preguntas_enviadas(&e).len();
    assert_eq!(
        tocar(&s, "wamid.ambiguo", anterior.clone()).await,
        ResultadoAsamblea::Atendido { respuestas: 2 }
    );
    assert_eq!(quien_voto(&e, &p), vec![(e.bienes[0], a[0])], "no votó");
    let reenviadas = preguntas_enviadas(&e).split_off(antes);
    assert_eq!(reenviadas.len(), 2);
    assert!(reenviadas[0].0.ends_with("Vota por: T1-201"));
    assert!(reenviadas[1].0.ends_with("Vota por: T1-301"));

    // Los botones nuevos sí votan, cada uno por su inmueble.
    tocar(&s, "wamid.2", boton_de(&e, "T1-301", 0)).await;
    tocar(&s, "wamid.1", boton_de(&e, "T1-201", 0)).await;
    let votaron = quien_voto(&e, &p);
    assert_eq!(votaron[1..], [(e.bienes[2], a[2]), (e.bienes[1], a[1])]);

    // Con todos los presentes ya votados solo se avisa.
    let antes = preguntas_enviadas(&e).len();
    tocar(&s, "wamid.tarde", anterior.clone()).await;
    assert_eq!(preguntas_enviadas(&e).len(), antes);
    assert_eq!(quien_voto(&e, &p).len(), 3);
    assert!(
        textos_outbox(&e)
            .last()
            .is_some_and(|t| t.contains("ya votaron"))
    );

    // Cerrada la pregunta, no se reenvía nada.
    cerrar_pregunta(&e.unidad, &reloj, &e.ctx, r.id, p.pregunta.id)
        .await
        .expect("cierra");
    tocar(&s, "wamid.cerrada", anterior).await;
    assert_eq!(preguntas_enviadas(&e).len(), antes);
    assert!(
        textos_outbox(&e)
            .last()
            .is_some_and(|t| t.contains("ya cerró"))
    );
}

#[tokio::test]
async fn votar_desde_el_chat_reenvia_solo_lo_pendiente() {
    let e = entorno();
    let (r, a) = instalada_con(&e, ConfiguracionReunion::default()).await;
    let p1 = pregunta_abierta(&e, &r, si_no()).await;
    let directorio = Directorio(vec![AsistenciaTelefono {
        tenant_id: e.ctx.tenant_id,
        copropiedad: "PH".into(),
        reunion_id: r.id,
        titulo: r.titulo.clone(),
        asistente_id: a,
        linea: Some("PNID".into()),
        confirmado: true,
    }]);
    let tel = telefono(0);
    let antes = e.unidad.outbox().len();

    let n = super::whatsapp::reenviar_preguntas_abiertas(
        &e.unidad,
        &directorio,
        &reloj(),
        &entrante(
            &tel,
            "wamid.chat",
            ContenidoEntrante::Texto {
                cuerpo: "menú".into(),
            },
        ),
    )
    .await
    .expect("reenvía");
    assert_eq!(n, 1);
    assert!(e.unidad.outbox().len() > antes);

    emitir_voto(&e.unidad, &reloj(), &e.ctx, voto(&r, &p1, a, 0, "web"))
        .await
        .expect("vota");
    let n = super::whatsapp::reenviar_preguntas_abiertas(
        &e.unidad,
        &directorio,
        &reloj(),
        &entrante(
            &tel,
            "wamid.chat2",
            ContenidoEntrante::Texto {
                cuerpo: "menú".into(),
            },
        ),
    )
    .await
    .expect("reenvía");
    assert_eq!(n, 0, "ya votó");
}

#[test]
fn opciones_de_texto_entiende_numeros_y_si_no() {
    let p = PreguntaGuardada {
        pregunta: domain::Pregunta {
            id: PreguntaId::nuevo(),
            reunion_id: ReunionId::nuevo(),
            enunciado: "x".into(),
            tipo: TipoPregunta::SeleccionMultiple,
            tipo_voto: TipoVoto::Nominal,
            base_computo: domain::BaseComputo::Coeficiente,
            regla_mayoria: ReglaMayoria::Simple,
            max_selecciones: 2,
            cupos: None,
            cargo: None,
            estado: domain::EstadoPregunta::Abierta,
            opciones: ["Sí", "No", "Otra"]
                .iter()
                .enumerate()
                .map(|(i, t)| domain::OpcionPregunta {
                    id: OpcionId::nuevo(),
                    orden: u16::try_from(i + 1).expect("orden"),
                    texto: (*t).into(),
                    en_blanco: false,
                })
                .collect(),
        },
        orden: 1,
        punto_id: None,
        temporizador_segundos: None,
        cierra_en: None,
        abierta_en: None,
        cerrada_en: None,
        resultado: None,
        candidatos: Vec::new(),
        roles_aplicados_en: None,
    };
    use super::whatsapp::opciones_de_texto as o;
    let ids = |v: &[usize]| {
        v.iter()
            .map(|i| p.pregunta.opciones[*i].id)
            .collect::<Vec<_>>()
    };
    assert_eq!(o(&p, "1,3"), Some(ids(&[0, 2])));
    assert_eq!(o(&p, " Sí "), Some(ids(&[0])));
    assert_eq!(o(&p, "no"), Some(ids(&[1])));
    assert_eq!(o(&p, "9"), None);
    assert_eq!(o(&p, "hola"), None);
}

#[tokio::test]
async fn la_ordinaria_nace_con_el_orden_del_dia_estandar_del_anio_de_la_asamblea() {
    let e = entorno();
    let r = crear_reunion(
        &e.unidad,
        &reloj(),
        &e.ctx,
        nueva(Modalidad::Presencial, ConfiguracionReunion::default()),
    )
    .await
    .expect("crea");

    let puntos = ver_reunion(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("ve")
        .puntos;
    assert_eq!(puntos.len(), 15);
    assert!(
        puntos
            .iter()
            .enumerate()
            .all(|(i, p)| usize::from(p.orden) == i + 1)
    );
    assert!(puntos[8].titulo.ends_with("al 31 de diciembre de 2025"));
    assert!(puntos[9].titulo.ends_with("presupuesto del año 2026"));

    // Sigue siendo editable en borrador: se quita un punto y se agrega otro.
    eliminar_punto(&e.unidad, &reloj(), &e.ctx, r.id, puntos[14].id)
        .await
        .expect("quita");
    guardar_punto(
        &e.unidad,
        &reloj(),
        &e.ctx,
        r.id,
        None,
        DatosPunto {
            orden: 15,
            titulo: "Cierre".into(),
            descripcion: None,
        },
    )
    .await
    .expect("agrega");
}

#[tokio::test]
async fn solo_la_ordinaria_que_se_reune_carga_el_orden_del_dia_estandar() {
    let e = entorno();
    let mut extraordinaria = nueva(Modalidad::Presencial, ConfiguracionReunion::default());
    extraordinaria.tipo = TipoReunion::Extraordinaria;
    let mut escrita = nueva(Modalidad::Escrita, ConfiguracionReunion::default());
    escrita.plazo_respuesta = Some(escrita.fecha_programada + Duration::days(10));

    for n in [extraordinaria, escrita] {
        let r = crear_reunion(&e.unidad, &reloj(), &e.ctx, n)
            .await
            .expect("crea");
        let puntos = ver_reunion(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("ve")
            .puntos;
        assert!(puntos.is_empty());
    }
}

// ---------------------------------------------------------------------------------------------
// Segunda convocatoria revisada, orden de puntos y preguntas, preguntas base
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn la_segunda_convocatoria_se_propone_y_se_envia_con_los_datos_revisados() {
    let e = entorno();
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    registrar(&e, &r, 1, &[]).await.expect("registra 0.25");

    let propuesta = proponer_segunda(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("propone");
    let local = propuesta
        .fecha_programada
        .with_timezone(&domain::reserva::Tz::bogota());
    assert_eq!(local.hour(), 20, "la propuesta legal es a las 8:00 p. m.");
    assert_eq!(propuesta.lugar.as_deref(), Some("Salón comunal"));
    // Proponer no crea ni cancela nada.
    assert_eq!(e.unidad.datos().asambleas.reuniones.len(), 1);

    let elegidos = DatosSegunda {
        fecha_programada: propuesta.fecha_programada + Duration::days(2),
        lugar: Some("Club house".into()),
        enlace_video: Some("https://meet.example/abc".into()),
    };
    let segunda = convocar_segunda(
        &e.unidad,
        &reloj(),
        &e.ctx,
        r.id,
        Some(elegidos.clone()),
        EnvioConvocatoriaOpciones::default(),
    )
    .await
    .expect("segunda");
    assert_eq!(segunda.reunion.fecha_programada, elegidos.fecha_programada);
    assert_eq!(segunda.reunion.lugar.as_deref(), Some("Club house"));
    assert_eq!(
        segunda.reunion.enlace_video.as_deref(),
        Some("https://meet.example/abc")
    );
    assert_eq!(segunda.reunion.estado, EstadoReunion::Convocada);
}

#[tokio::test]
async fn la_segunda_convocatoria_no_acepta_una_fecha_pasada_ni_anterior_a_la_primera() {
    let e = entorno();
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    registrar(&e, &r, 1, &[]).await.expect("registra 0.25");
    for fecha in [ahora() - Duration::days(1), r.fecha_programada] {
        let err = convocar_segunda(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            Some(DatosSegunda {
                fecha_programada: fecha,
                lugar: None,
                enlace_video: None,
            }),
            EnvioConvocatoriaOpciones::default(),
        )
        .await;
        assert!(matches!(err, Err(AppError::Validacion(_))), "{fecha}");
    }
    // Nada quedó a medias: la primera sigue en registro.
    let original = e
        .unidad
        .datos()
        .asambleas
        .reuniones
        .into_iter()
        .find(|x| x.id == r.id)
        .expect("primera");
    assert_eq!(original.estado, EstadoReunion::EnRegistro);
}

#[tokio::test]
async fn no_se_propone_la_segunda_si_hay_quorum() {
    let e = entorno();
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    registrar(&e, &r, 0, &[1]).await.expect("registra 0.55");
    let err = proponer_segunda(&e.unidad, &reloj(), &e.ctx, r.id).await;
    assert!(matches!(err, Err(AppError::Conflicto(m)) if m.contains("quórum")));
}

#[tokio::test]
async fn reordena_los_puntos_pendientes_y_respeta_los_ya_tratados() {
    let e = entorno();
    let r = crear_reunion(
        &e.unidad,
        &reloj(),
        &e.ctx,
        nueva(Modalidad::Presencial, ConfiguracionReunion::default()),
    )
    .await
    .expect("crea");
    let puntos = ver_reunion(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("ve")
        .puntos;
    let mut ids: Vec<_> = puntos.iter().map(|p| p.id).collect();
    // El último pasa al primer lugar.
    let ultimo = ids.pop().expect("hay puntos");
    ids.insert(0, ultimo);
    let nuevo = reordenar_puntos(&e.unidad, &reloj(), &e.ctx, r.id, &ids)
        .await
        .expect("reordena");
    assert_eq!(nuevo.iter().map(|p| p.id).collect::<Vec<_>>(), ids);
    assert!(
        nuevo
            .iter()
            .enumerate()
            .all(|(i, p)| usize::from(p.orden) == i + 1)
    );

    // Un id repetido o faltante se rechaza y no cambia nada.
    let mut incompleto = ids.clone();
    incompleto.pop();
    for malo in [incompleto, vec![ids[0]; ids.len()]] {
        let err = reordenar_puntos(&e.unidad, &reloj(), &e.ctx, r.id, &malo).await;
        assert!(matches!(err, Err(AppError::Dominio(_))));
    }
}

#[tokio::test]
async fn durante_la_reunion_los_puntos_tratados_conservan_su_lugar() {
    let e = entorno();
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    registrar(&e, &r, 0, &[1]).await.expect("registra 0.55");
    let r = instalar(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("instala");
    let puntos = ver_reunion(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("ve")
        .puntos;
    // El primer punto ya se trató: solo los demás se pueden mover.
    super::reuniones::cambiar_estado_punto(
        &e.unidad,
        &reloj(),
        &e.ctx,
        r.id,
        puntos[0].id,
        domain::EstadoPunto::EnCurso,
    )
    .await
    .expect("en curso");
    let mut pendientes: Vec<_> = puntos[1..].iter().map(|p| p.id).collect();
    pendientes.reverse();
    let nuevo = reordenar_puntos(&e.unidad, &reloj(), &e.ctx, r.id, &pendientes)
        .await
        .expect("reordena");
    assert_eq!(nuevo[0].id, puntos[0].id, "el punto en curso no se mueve");
    assert_eq!(
        nuevo[1..].iter().map(|p| p.id).collect::<Vec<_>>(),
        pendientes
    );
    // Incluir el punto en curso no es válido.
    let con_tratado: Vec<_> = nuevo.iter().map(|p| p.id).collect();
    assert!(
        reordenar_puntos(&e.unidad, &reloj(), &e.ctx, r.id, &con_tratado)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn sin_permiso_no_se_reordena() {
    let e = entorno();
    let r = crear_reunion(
        &e.unidad,
        &reloj(),
        &e.ctx,
        nueva(Modalidad::Presencial, ConfiguracionReunion::default()),
    )
    .await
    .expect("crea");
    let sin_permiso = Contexto::de_cuenta(
        e.ctx.tenant_id,
        CuentaId::nuevo(),
        ConjuntoPermisos::vacio(),
    );
    assert!(matches!(
        reordenar_puntos(&e.unidad, &reloj(), &sin_permiso, r.id, &[]).await,
        Err(AppError::SinPermiso(_))
    ));
    assert!(matches!(
        reordenar_preguntas(&e.unidad, &reloj(), &sin_permiso, r.id, &[]).await,
        Err(AppError::SinPermiso(_))
    ));
}

#[tokio::test]
async fn la_ordinaria_nace_con_las_tres_preguntas_base_ligadas_a_su_punto() {
    let e = entorno();
    let r = crear_reunion(
        &e.unidad,
        &reloj(),
        &e.ctx,
        nueva(Modalidad::Presencial, ConfiguracionReunion::default()),
    )
    .await
    .expect("crea");
    let preguntas = listar_preguntas(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("lista");
    let enunciados: Vec<_> = preguntas
        .iter()
        .map(|p| p.pregunta.enunciado.as_str())
        .collect();
    assert_eq!(
        enunciados,
        [
            "¿Aprueba el orden del día?",
            "¿Aprueba los estados financieros del período 2025?",
            "¿Aprueba el presupuesto para el año 2026?",
        ]
    );
    assert!(preguntas.iter().all(|p| {
        p.pregunta.tipo == TipoPregunta::SiNo
            && p.pregunta.estado == domain::EstadoPregunta::Borrador
            && p.pregunta.opciones.len() == 2
    }));
    let puntos = ver_reunion(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("ve")
        .puntos;
    let punto_de = |q: usize| {
        let id = preguntas[q].punto_id.expect("ligada a un punto");
        puntos
            .iter()
            .find(|p| p.id == id)
            .expect("punto")
            .titulo
            .clone()
    };
    assert!(punto_de(0).contains("orden del día"));
    assert!(punto_de(1).contains("estados financieros"));
    assert!(punto_de(2).contains("presupuesto"));
}

#[tokio::test]
async fn solo_la_ordinaria_que_se_reune_carga_las_preguntas_base() {
    let e = entorno();
    let mut extraordinaria = nueva(Modalidad::Presencial, ConfiguracionReunion::default());
    extraordinaria.tipo = TipoReunion::Extraordinaria;
    let mut escrita = nueva(Modalidad::Escrita, ConfiguracionReunion::default());
    escrita.plazo_respuesta = Some(escrita.fecha_programada + Duration::days(10));
    for n in [extraordinaria, escrita] {
        let r = crear_reunion(&e.unidad, &reloj(), &e.ctx, n)
            .await
            .expect("crea");
        let preguntas = listar_preguntas(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("lista");
        assert!(preguntas.is_empty());
    }
}

#[tokio::test]
async fn reordena_las_preguntas_en_borrador_y_las_abiertas_conservan_su_lugar() {
    let e = entorno();
    let r = en_registro(&e, ConfiguracionReunion::default()).await;
    registrar(&e, &r, 0, &[1]).await.expect("registra 0.55");
    let r = instalar(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("instala");
    let base = listar_preguntas(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("lista");
    assert_eq!(base.len(), 3);
    // La primera se abre: queda fija; las otras dos se intercambian.
    abrir_pregunta(&e.unidad, &reloj(), &e.ctx, r.id, base[0].pregunta.id)
        .await
        .expect("abre");
    let orden = [base[2].pregunta.id, base[1].pregunta.id];
    let nuevas = reordenar_preguntas(&e.unidad, &reloj(), &e.ctx, r.id, &orden)
        .await
        .expect("reordena");
    assert_eq!(
        nuevas.iter().map(|p| p.pregunta.id).collect::<Vec<_>>(),
        [
            base[0].pregunta.id,
            base[2].pregunta.id,
            base[1].pregunta.id
        ]
    );
    // La abierta no se puede incluir.
    let con_abierta = [
        base[0].pregunta.id,
        base[2].pregunta.id,
        base[1].pregunta.id,
    ];
    assert!(
        reordenar_preguntas(&e.unidad, &reloj(), &e.ctx, r.id, &con_abierta)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn una_pregunta_nueva_se_agrega_despues_de_las_base() {
    let e = entorno();
    let r = crear_reunion(
        &e.unidad,
        &reloj(),
        &e.ctx,
        nueva(Modalidad::Presencial, ConfiguracionReunion::default()),
    )
    .await
    .expect("crea");
    let nueva_pregunta = crear_pregunta(&e.unidad, &reloj(), &e.ctx, r.id, si_no())
        .await
        .expect("crea pregunta");
    assert_eq!(nueva_pregunta.orden, 4);
}

/// Texto de los correos de convocatoria encolados.
fn correos(e: &Entorno) -> Vec<String> {
    e.unidad
        .outbox()
        .into_iter()
        .filter_map(|(_, ev)| match ev.mensaje {
            MensajeOutbox::Correo(c) => Some(c.texto),
            _ => None,
        })
        .collect()
}

/// Token del enlace de recibido que trae un correo.
fn token_del_correo(texto: &str) -> String {
    texto
        .split("#t=")
        .nth(1)
        .and_then(|t| t.split_whitespace().next())
        .expect("el correo trae el enlace")
        .to_owned()
}

#[tokio::test]
async fn el_correo_lleva_un_enlace_de_recibido_que_se_confirma_una_sola_vez() {
    let e = entorno();
    e.unidad.con_datos(|d| {
        for (i, p) in d.personas.iter_mut().enumerate() {
            p.correo = Some(DireccionCorreo::new(&format!("dueno{i}@ph.co")).expect("correo"));
        }
    });
    let r = borrador_con_punto(&e, Duration::days(20)).await;
    let envio = EnvioConvocatoriaOpciones {
        url_web: Some("https://app.dad.co"),
        ..EnvioConvocatoriaOpciones::default()
    };
    let enviada = convocar(&e.unidad, &reloj(), &e.ctx, r.id, envio)
        .await
        .expect("convoca");
    assert!(enviada.envios_correo > 0);

    let textos = correos(&e);
    let enlace = format!(
        "https://app.dad.co/recibido/{}#t=",
        e.ctx.tenant_id.as_uuid()
    );
    assert!(textos.iter().all(|t| t.contains(&enlace)));
    let tokens: std::collections::BTreeSet<_> =
        textos.iter().map(|t| token_del_correo(t)).collect();
    assert_eq!(
        tokens.len(),
        textos.len(),
        "cada correo trae su propio enlace"
    );
    let token = token_del_correo(&textos[0]);

    // Abrir el enlace no confirma nada: solo muestra la convocatoria.
    let visto = ver_recibo_convocatoria(&e.unidad, &reloj(), &e.ctx, &token)
        .await
        .expect("ve");
    assert_eq!(visto.reunion.id, r.id);
    assert_eq!(visto.copropiedad, "PH en memoria");
    assert!(visto.recibido_en.is_none());

    let primera = confirmar_recibo_convocatoria(&e.unidad, &reloj(), &e.ctx, &token)
        .await
        .expect("confirma");
    assert_eq!(primera.recibido_en, Some(ahora()));
    let tarde = RelojFijo(ahora() + Duration::hours(5));
    let repetida = confirmar_recibo_convocatoria(&e.unidad, &tarde, &e.ctx, &token)
        .await
        .expect("idempotente");
    assert_eq!(
        repetida.recibido_en,
        Some(ahora()),
        "conserva la primera fecha"
    );

    let constancias = constancias_convocatoria(&e.unidad, &reloj(), &e.ctx, r.id)
        .await
        .expect("constancias");
    assert_eq!(
        constancias
            .iter()
            .filter(|c| c.recibido_en.is_some())
            .count(),
        1,
        "solo quien confirmó figura como recibido"
    );
}

#[tokio::test]
async fn sin_direccion_web_el_correo_sale_sin_enlace_y_un_token_ajeno_se_rechaza() {
    let e = entorno();
    e.unidad.con_datos(|d| {
        for p in &mut d.personas {
            p.correo = Some(DireccionCorreo::new("dueno@ph.co").expect("correo"));
        }
    });
    let r = borrador_con_punto(&e, Duration::days(20)).await;
    convocar(
        &e.unidad,
        &reloj(),
        &e.ctx,
        r.id,
        EnvioConvocatoriaOpciones::default(),
    )
    .await
    .expect("convoca");

    assert!(correos(&e).iter().all(|t| !t.contains("#t=")));
    let err = confirmar_recibo_convocatoria(&e.unidad, &reloj(), &e.ctx, "token-inventado").await;
    assert!(matches!(err, Err(AppError::NoAutenticado)));
    let err = ver_recibo_convocatoria(&e.unidad, &reloj(), &e.ctx, "token-inventado").await;
    assert!(matches!(err, Err(AppError::NoAutenticado)));
}

// ---------------------------------------------------------------------------------------------
// Código de registro y autorregistro (asambleas remotas y mixtas)
// ---------------------------------------------------------------------------------------------

mod autorregistro {
    use domain::{EstadoAutorregistro, FormaAsistencia, importacion::Documento};

    use super::*;
    use crate::{
        casos_uso::asambleas::autorregistro::{
            AprobacionAutorregistro, CorreccionAutorregistro, SolicitudAutorregistro,
            aprobar_autorregistro, autorregistrar, consultar_autorregistro, corregir_autorregistro,
            listar_autorregistros, rechazar_autorregistro, regenerar_codigos, ver_registro_publico,
        },
        puertos::asambleas::Autorregistro,
    };

    const WEB: &str = "https://app.dad.co";

    /// Dueño de cada bien con documento y correo, para poder compararlo.
    fn con_documentos(e: &Entorno) {
        e.unidad.con_datos(|d| {
            for (i, p) in d.personas.iter_mut().enumerate() {
                p.documento = Some(Documento::new(&format!("10100{i}000")).expect("documento"));
                p.correo = Some(DireccionCorreo::new(&format!("dueno{i}@ph.co")).expect("correo"));
            }
        });
    }

    /// Asamblea mixta convocada (aún sin abrir el registro).
    async fn convocada(e: &Entorno, modalidad: Modalidad) -> Reunion {
        con_documentos(e);
        let mut n = nueva(modalidad, ConfiguracionReunion::default());
        n.fecha_programada = ahora() + Duration::days(20);
        let r = crear_reunion(&e.unidad, &reloj(), &e.ctx, n)
            .await
            .expect("crea");
        convocar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            EnvioConvocatoriaOpciones {
                url_web: Some(WEB),
                ..EnvioConvocatoriaOpciones::default()
            },
        )
        .await
        .expect("convoca");
        ver_reunion(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("reunión")
            .reunion
    }

    /// Lee algo de los datos del doble en memoria.
    fn leer<T>(
        e: &Entorno,
        f: impl FnOnce(&mut crate::puertos::unidad_trabajo::memoria::Datos) -> T,
    ) -> T {
        let mut salida = None;
        e.unidad.con_datos(|d| salida = Some(f(d)));
        salida.expect("se ejecutó")
    }

    fn codigo_de(e: &Entorno, r: &Reunion, bien: usize) -> String {
        leer(e, |d| {
            d.asambleas
                .codigos
                .iter()
                .find(|c| c.reunion == r.id && c.bien == e.bienes[bien])
                .map(|c| c.estado.codigo.clone())
        })
        .expect("el bien tiene código")
    }

    fn solicitud(
        r: &Reunion,
        bien: usize,
        codigo: &str,
        documento: &str,
    ) -> SolicitudAutorregistro {
        SolicitudAutorregistro {
            reunion_id: r.id,
            codigo_bien: format!("T1-{}01", bien + 1),
            codigo: codigo.into(),
            nombre: "Ana Pérez".into(),
            documento: documento.into(),
            // Uno por bien: un celular es de un solo asistente.
            telefono: Some(format!("30012345{}", 67 + bien)),
            correo: Some("ana@correo.co".into()),
            asistencia: Some(FormaAsistencia::Videollamada),
        }
    }

    fn mal(codigo: &str) -> String {
        if codigo == "0000" {
            "1111".into()
        } else {
            "0000".into()
        }
    }

    fn plantillas_de_confirmacion(e: &Entorno) -> usize {
        e.unidad
            .outbox()
            .into_iter()
            .filter(|(_, ev)| {
                matches!(&ev.mensaje, MensajeOutbox::WhatsApp(m)
                    if matches!(&m.contenido, ContenidoSaliente::Plantilla { nombre, .. }
                        if nombre == "confirmar_asistencia"))
            })
            .count()
    }

    #[tokio::test]
    async fn convocar_genera_un_codigo_de_cuatro_digitos_por_bien_y_lo_manda_en_el_correo_de_una_mixta()
     {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        for i in 0..e.bienes.len() {
            let c = codigo_de(&e, &r, i);
            assert_eq!(c.len(), 4);
            assert!(c.bytes().all(|b| b.is_ascii_digit()));
        }
        let c0 = codigo_de(&e, &r, 0);
        let correo = correos(&e)
            .into_iter()
            .find(|t| t.contains("Inmueble T1-101"))
            .expect("el correo del primer dueño trae sus códigos");
        assert!(correo.contains(&format!("Inmueble T1-101: código {c0}")));
        assert!(correo.contains("Salón comunal o por videollamada"));
        assert!(
            !correo.contains("meet.example"),
            "el enlace de la videollamada se entrega al registrar el ingreso"
        );
    }

    #[tokio::test]
    async fn el_correo_trae_un_solo_enlace_y_el_orden_del_dia() {
        let e = entorno();
        convocada(&e, Modalidad::Mixta).await;
        let personal = format!("{WEB}/recibido/{}#t=", e.ctx.tenant_id.as_uuid());
        let mut correos = 0;
        for (_, ev) in e.unidad.outbox() {
            let MensajeOutbox::Correo(c) = ev.mensaje else {
                continue;
            };
            correos += 1;
            let html = c.html.expect("lleva HTML");
            for version in [&c.texto, &html] {
                assert_eq!(version.matches("http").count(), 1, "{version}");
                assert!(version.contains(&personal));
                assert!(version.contains("Orden del día"));
            }
        }
        assert!(correos > 0);
    }

    #[tokio::test]
    async fn la_plantilla_de_whatsapp_lleva_el_enlace_personal() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        let donde = e
            .unidad
            .outbox()
            .into_iter()
            .find_map(|(_, ev)| match ev.mensaje {
                MensajeOutbox::WhatsApp(m) => match m.contenido {
                    ContenidoSaliente::Plantilla {
                        nombre, parametros, ..
                    } if nombre == "convocatoria_asamblea" => {
                        assert_eq!(parametros.len(), 4, "la plantilla aprobada tiene cuatro");
                        parametros.last().cloned()
                    }
                    _ => None,
                },
                _ => None,
            })
            .expect("sale la plantilla");
        assert!(donde.starts_with("Salón comunal o por videollamada."));
        let token = token_del_correo(&donde);
        confirmar_recibo_convocatoria(&e.unidad, &reloj(), &e.ctx, &token)
            .await
            .expect("confirma");
        let recibidas: Vec<_> = constancias_convocatoria(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("constancias")
            .into_iter()
            .filter(|c| c.recibido_en.is_some())
            .map(|c| c.canal)
            .collect();
        assert_eq!(
            recibidas,
            [crate::puertos::asambleas::CanalConvocatoria::Whatsapp],
            "confirmar desde WhatsApp no marca el correo"
        );
    }

    #[tokio::test]
    async fn la_pagina_personal_trae_los_inmuebles_para_registrarse_sin_escribir_codigos() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        let correo = correos(&e)
            .into_iter()
            .find(|t| t.contains("Inmueble T1-101"))
            .expect("correo");
        let token = token_del_correo(&correo);
        let ver = async || {
            ver_recibo_convocatoria(&e.unidad, &reloj(), &e.ctx, &token)
                .await
                .expect("ve")
        };

        let antes = ver().await;
        assert!(antes.acepta_registro);
        let bien = &antes.bienes[0];
        assert_eq!(bien.codigo_bien, "T1-101");
        assert_eq!(bien.codigo_registro, codigo_de(&e, &r, 0));
        assert_eq!((bien.registro, bien.representado), (None, false));
        assert!(
            antes.bienes.iter().all(|b| correo.contains(&b.codigo_bien)),
            "solo los suyos"
        );

        let codigo = bien.codigo_registro.clone();
        autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 0, &codigo, "101000000"),
        )
        .await
        .expect("se registra");
        assert_eq!(
            ver().await.bienes[0].registro,
            Some(EstadoAutorregistro::Pendiente)
        );
    }

    #[tokio::test]
    async fn en_una_mixta_hay_que_decir_como_se_asiste() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        let mut s = solicitud(&r, 0, &codigo_de(&e, &r, 0), "101000000");
        s.asistencia = None;
        let err = autorregistrar(&e.unidad, &reloj(), &e.ctx, s.clone()).await;
        assert!(matches!(err, Err(AppError::Dominio(_))), "{err:?}");
        s.asistencia = Some(FormaAsistencia::Salon);
        let a = autorregistrar(&e.unidad, &reloj(), &e.ctx, s)
            .await
            .expect("registra");
        assert_eq!(a.asistencia, Some(FormaAsistencia::Salon));
    }

    #[tokio::test]
    async fn sin_enlace_de_videollamada_no_se_convoca_y_despues_se_puede_cambiar() {
        let e = entorno();
        for modalidad in [Modalidad::Virtual, Modalidad::Mixta] {
            let mut n = nueva(modalidad, ConfiguracionReunion::default());
            n.enlace_video = None;
            let r = crear_reunion(&e.unidad, &reloj(), &e.ctx, n)
                .await
                .expect("en borrador puede faltar");
            let convoca = async || {
                convocar(
                    &e.unidad,
                    &reloj(),
                    &e.ctx,
                    r.id,
                    EnvioConvocatoriaOpciones::default(),
                )
                .await
            };
            let err = convoca().await;
            assert!(matches!(err, Err(AppError::Validacion(_))), "{err:?}");
            let definir = async |url: &str| {
                definir_enlace_video(&e.unidad, &reloj(), &e.ctx, r.id, url).await
            };
            assert!(matches!(
                definir("javascript:alert(1)").await,
                Err(AppError::Dominio(_))
            ));
            definir("https://meet.example/uno").await.expect("define");
            convoca().await.expect("convoca");
            let cambiada = definir("https://meet.example/dos")
                .await
                .expect("ya convocada también");
            assert_eq!(
                cambiada.enlace_video.as_deref(),
                Some("https://meet.example/dos")
            );
        }
    }

    #[tokio::test]
    async fn una_presencial_no_tiene_videollamada_y_cambiarla_exige_permiso() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Presencial).await;
        let url = "https://meet.example/abc";
        let err = definir_enlace_video(&e.unidad, &reloj(), &e.ctx, r.id, url).await;
        assert!(matches!(err, Err(AppError::Conflicto(_))), "{err:?}");
        let mut ctx = e.ctx.clone();
        ctx.permisos = ConjuntoPermisos::default();
        let err = definir_enlace_video(&e.unidad, &reloj(), &ctx, r.id, url).await;
        assert!(matches!(err, Err(AppError::SinPermiso(_))), "{err:?}");
    }

    #[tokio::test]
    async fn una_asamblea_presencial_manda_los_codigos_en_el_correo_para_adelantar_el_registro() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Presencial).await;
        let c0 = codigo_de(&e, &r, 0);
        let correo = correos(&e)
            .into_iter()
            .find(|t| t.contains("Inmueble T1-101"))
            .expect("el correo del primer dueño trae sus códigos");
        assert!(correo.contains(&format!("Inmueble T1-101: código {c0}")));
        assert!(correo.contains("adelante su registro"));
        assert!(
            !correo.contains("videollamada"),
            "no le dice que asista virtualmente"
        );
    }

    #[tokio::test]
    async fn con_el_codigo_correcto_el_registro_queda_pendiente_y_no_sale_ningun_mensaje() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        let antes = e.unidad.outbox().len();
        let a = autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 0, &codigo_de(&e, &r, 0), "101.000.000"),
        )
        .await
        .expect("se registra");
        assert_eq!(a.estado, EstadoAutorregistro::Pendiente);
        assert_eq!(a.documento, "101000000", "el documento queda normalizado");
        assert_eq!(a.telefono.as_deref(), Some("573001234567"));
        assert_eq!(e.unidad.outbox().len(), antes, "nada sale antes de validar");
    }

    #[tokio::test]
    async fn el_inmueble_y_el_codigo_invalidos_dan_el_mismo_error() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        let bueno = codigo_de(&e, &r, 0);
        let codigo_malo = autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 0, &mal(&bueno), "1"),
        )
        .await
        .expect_err("código malo");
        let mut sin_bien = solicitud(&r, 0, &bueno, "1");
        sin_bien.codigo_bien = "ZZ-999".into();
        let bien_malo = autorregistrar(&e.unidad, &reloj(), &e.ctx, sin_bien)
            .await
            .expect_err("bien malo");
        assert_eq!(codigo_malo.to_string(), bien_malo.to_string());
    }

    #[tokio::test]
    async fn tres_fallos_bloquean_el_bien_aun_con_el_codigo_correcto_y_se_libera_a_los_quince_minutos()
     {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        let bueno = codigo_de(&e, &r, 0);
        for _ in 0..2 {
            let err = autorregistrar(
                &e.unidad,
                &reloj(),
                &e.ctx,
                solicitud(&r, 0, &mal(&bueno), "101000000"),
            )
            .await
            .expect_err("falla");
            assert!(matches!(err, AppError::Validacion(_)));
        }
        let tercero = autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 0, &mal(&bueno), "101000000"),
        )
        .await
        .expect_err("el tercero bloquea");
        assert!(matches!(tercero, AppError::DemasiadosIntentos));

        // Los fallos quedaron guardados aunque la petición respondió error: el correcto no sirve.
        let bloqueado = autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 0, &bueno, "101000000"),
        )
        .await
        .expect_err("bloqueado");
        assert!(matches!(bloqueado, AppError::DemasiadosIntentos));

        // Otro inmueble no se afecta.
        autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 1, &codigo_de(&e, &r, 1), "101001000"),
        )
        .await
        .expect("el otro bien sigue libre");

        let despues = RelojFijo(ahora() + Duration::minutes(16));
        autorregistrar(
            &e.unidad,
            &despues,
            &e.ctx,
            solicitud(&r, 0, &bueno, "101000000"),
        )
        .await
        .expect("pasado el bloqueo vuelve a servir");
    }

    #[tokio::test]
    async fn un_acierto_reinicia_los_fallos() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        let bueno = codigo_de(&e, &r, 0);
        for _ in 0..2 {
            autorregistrar(
                &e.unidad,
                &reloj(),
                &e.ctx,
                solicitud(&r, 0, &mal(&bueno), "1"),
            )
            .await
            .expect_err("falla");
        }
        consultar_autorregistro(&e.unidad, &reloj(), &e.ctx, r.id, "T1-101", &bueno)
            .await
            .expect_err("aún no tiene registro, pero el código es correcto");
        let c = leer(&e, |d| {
            d.asambleas
                .codigos
                .iter()
                .find(|c| c.bien == e.bienes[0])
                .map(|c| c.estado.intentos_fallidos)
        });
        assert_eq!(c, Some(0), "el acierto reinició los intentos");
    }

    #[tokio::test]
    async fn un_inmueble_no_se_registra_dos_veces() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        let c = codigo_de(&e, &r, 0);
        autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 0, &c, "101000000"),
        )
        .await
        .expect("primero");
        let otra = autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 0, &c, "999999999"),
        )
        .await
        .expect_err("segundo");
        assert!(matches!(otra, AppError::Conflicto(_)));
    }

    #[tokio::test]
    async fn exige_celular_o_correo_y_un_documento_valido() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        let c = codigo_de(&e, &r, 0);
        let mut sin_contacto = solicitud(&r, 0, &c, "101000000");
        sin_contacto.telefono = None;
        sin_contacto.correo = None;
        assert!(matches!(
            autorregistrar(&e.unidad, &reloj(), &e.ctx, sin_contacto).await,
            Err(AppError::Validacion(_))
        ));
        assert!(
            autorregistrar(&e.unidad, &reloj(), &e.ctx, solicitud(&r, 0, &c, "!!"))
                .await
                .is_err()
        );
        let mut solo_correo = solicitud(&r, 0, &c, "101000000");
        solo_correo.telefono = None;
        autorregistrar(&e.unidad, &reloj(), &e.ctx, solo_correo)
            .await
            .expect("con solo correo basta");
    }

    /// Autorregistro pendiente del bien `i` (el dueño escribe su propio documento).
    async fn pendiente(e: &Entorno, r: &Reunion, i: usize) -> Autorregistro {
        autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(r, i, &codigo_de(e, r, i), &format!("10100{i}000")),
        )
        .await
        .expect("se registra")
    }

    async fn aprobar_con(
        e: &Entorno,
        r: &Reunion,
        a: &Autorregistro,
        aprobacion: AprobacionAutorregistro,
    ) -> AppResult<ResultadoRegistro> {
        aprobar_autorregistro(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            a.id,
            aprobacion,
            Some(WEB),
        )
        .await
    }

    #[tokio::test]
    async fn una_presencial_recibe_autorregistros_y_pendiente_no_cuenta_para_el_quorum() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Presencial).await;
        assert!(
            ver_registro_publico(&e.unidad, &reloj(), &e.ctx, r.id)
                .await
                .expect("la página pública existe")
                .acepta_registro
        );
        let a = pendiente(&e, &r, 0).await;
        assert_eq!(a.estado, EstadoAutorregistro::Pendiente);
        assert!(
            tx_asistentes(&e, r.id).await.is_empty(),
            "nadie cuenta mientras la mesa no apruebe"
        );
    }

    async fn tx_asistentes(e: &Entorno, reunion: ReunionId) -> Vec<FilaMesa> {
        asistentes_de_reunion(&e.unidad, &reloj(), &e.ctx, reunion)
            .await
            .expect("lista")
    }

    #[tokio::test]
    async fn en_una_presencial_aprobar_deja_presente_y_cuenta_para_el_quorum_sin_aviso_de_entrada()
    {
        let e = entorno();
        let r = convocada(&e, Modalidad::Presencial).await;
        let a = pendiente(&e, &r, 0).await;
        abrir_registro(&e.unidad, &reloj(), &e.ctx, r.id, Some(WEB))
            .await
            .expect("abre el registro");
        let antes = correos(&e).len();

        let res = aprobar_con(&e, &r, &a, AprobacionAutorregistro::default())
            .await
            .expect("aprueba");

        assert!(
            res.asistente.presente,
            "la mesa lo aprueba con la persona presente"
        );
        assert_eq!(res.asistente.metodo, MetodoRegistro::Mesa);
        assert_eq!(correos(&e).len(), antes, "no se le manda «entre a votar»");
        let filas = listar_autorregistros(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("lista");
        assert!(
            filas[0].autorregistro.notificado,
            "no se reenviará al reabrir"
        );
    }

    #[tokio::test]
    async fn la_busqueda_del_padron_muestra_el_registro_pendiente_del_bien_y_deja_de_mostrarlo_al_aprobarlo()
     {
        let e = entorno();
        let r = convocada(&e, Modalidad::Presencial).await;
        let a = pendiente(&e, &r, 0).await;
        abrir_registro(&e.unidad, &reloj(), &e.ctx, r.id, Some(WEB))
            .await
            .expect("abre el registro");
        let reloj = reloj();
        let buscar = |texto: &'static str| {
            crate::casos_uso::asambleas::registro::buscar_en_mesa(
                &e.unidad, &reloj, &e.ctx, r.id, texto,
            )
        };

        let antes = buscar("T1-101").await.expect("busca");
        let p = antes[0]
            .autorregistro_pendiente
            .as_ref()
            .expect("el bien tiene un registro adelantado esperando");
        assert_eq!((p.id, p.nombre.as_str()), (a.id, "Ana Pérez"));
        assert!(
            buscar("T1-201").await.expect("busca")[0]
                .autorregistro_pendiente
                .is_none(),
            "otro bien no lo tiene"
        );

        aprobar_con(&e, &r, &a, AprobacionAutorregistro::default())
            .await
            .expect("aprueba");

        assert!(
            buscar("T1-101").await.expect("busca")[0]
                .autorregistro_pendiente
                .is_none(),
            "aprobado ya no está pendiente"
        );
    }

    #[tokio::test]
    async fn en_una_presencial_no_se_aprueba_a_quien_esta_en_la_sala_con_el_registro_sin_abrir() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Presencial).await;
        let a = pendiente(&e, &r, 0).await;

        let err = aprobar_con(&e, &r, &a, AprobacionAutorregistro::default()).await;

        assert!(matches!(err, Err(AppError::Conflicto(_))), "{err:?}");
        assert!(tx_asistentes(&e, r.id).await.is_empty());
    }

    #[tokio::test]
    async fn en_una_mixta_la_mesa_elige_si_la_persona_esta_en_la_sala() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        let remota = pendiente(&e, &r, 0).await;
        let en_sala = pendiente(&e, &r, 1).await;
        abrir_registro(&e.unidad, &reloj(), &e.ctx, r.id, Some(WEB))
            .await
            .expect("abre el registro");

        let a = aprobar_con(&e, &r, &remota, AprobacionAutorregistro::default())
            .await
            .expect("aprueba");
        let b = aprobar_con(
            &e,
            &r,
            &en_sala,
            AprobacionAutorregistro {
                en_sala: true,
                ..AprobacionAutorregistro::default()
            },
        )
        .await
        .expect("aprueba");

        assert!(
            !a.asistente.presente,
            "quien se conecta entra con su papeleta"
        );
        assert!(
            b.asistente.presente,
            "quien está en la sala cuenta de una vez"
        );
    }

    #[tokio::test]
    async fn una_virtual_no_tiene_sala() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Virtual).await;
        let a = pendiente(&e, &r, 0).await;
        abrir_registro(&e.unidad, &reloj(), &e.ctx, r.id, Some(WEB))
            .await
            .expect("abre el registro");

        let err = aprobar_con(
            &e,
            &r,
            &a,
            AprobacionAutorregistro {
                en_sala: true,
                ..AprobacionAutorregistro::default()
            },
        )
        .await;

        assert!(matches!(err, Err(AppError::Validacion(_))), "{err:?}");
    }

    #[tokio::test]
    async fn el_poder_de_un_apoderado_puede_llegar_aparte_al_aprobar_en_la_sala() {
        let e = entorno();
        let r = {
            let mut n = nueva(
                Modalidad::Presencial,
                ConfiguracionReunion {
                    exigir_soporte_poder: true,
                    ..ConfiguracionReunion::default()
                },
            );
            n.fecha_programada = ahora() + Duration::days(20);
            con_documentos(&e);
            let r = crear_reunion(&e.unidad, &reloj(), &e.ctx, n)
                .await
                .expect("crea");
            convocar(
                &e.unidad,
                &reloj(),
                &e.ctx,
                r.id,
                EnvioConvocatoriaOpciones::default(),
            )
            .await
            .expect("convoca");
            abrir_registro(&e.unidad, &reloj(), &e.ctx, r.id, None)
                .await
                .expect("abre")
        };
        // Otro documento: entra como apoderado y la asamblea exige el soporte.
        let a = autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 0, &codigo_de(&e, &r, 0), "999888777"),
        )
        .await
        .expect("se registra");

        let sin = aprobar_con(&e, &r, &a, AprobacionAutorregistro::default()).await;
        assert!(matches!(sin, Err(AppError::Validacion(_))), "{sin:?}");

        let con = aprobar_con(
            &e,
            &r,
            &a,
            AprobacionAutorregistro {
                soporte_aparte: true,
                ..AprobacionAutorregistro::default()
            },
        )
        .await
        .expect("el poder llegó aparte");
        assert!(con.asistente.presente);
        let poderes = listar_poderes(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("poderes");
        assert!(poderes[0].soporte_aparte);
    }

    #[tokio::test]
    async fn aprobar_antes_de_abrir_crea_al_asistente_pero_no_envia_nada_hasta_abrir_el_registro() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        let a = autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 0, &codigo_de(&e, &r, 0), "101000000"),
        )
        .await
        .expect("se registra");
        let antes = e.unidad.outbox().len();

        let res = aprobar_autorregistro(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            a.id,
            AprobacionAutorregistro::default(),
            Some(WEB),
        )
        .await
        .expect("aprueba");
        // El documento es el del representante: entra como propietario, sin poder.
        assert_eq!(res.asistente.bienes.len(), 1);
        assert_eq!(
            res.asistente.bienes[0].calidad,
            domain::CalidadRepresentacion::Propietario
        );
        assert!(
            !res.asistente.presente,
            "una remota no cuenta para el quórum hasta ingresar"
        );
        assert_eq!(
            e.unidad.outbox().len(),
            antes,
            "con la asamblea convocada no sale nada"
        );

        abrir_registro(&e.unidad, &reloj(), &e.ctx, r.id, Some(WEB))
            .await
            .expect("abre el registro");
        assert_eq!(
            plantillas_de_confirmacion(&e),
            1,
            "al abrir sale la confirmación de WhatsApp"
        );
        assert!(
            correos(&e).iter().any(|t| t.contains("aprobó su registro")),
            "y el aviso por correo"
        );

        // Abrir de nuevo (o reenviar) no repite lo ya enviado.
        let otra = ver_reunion(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("reunión");
        assert_eq!(otra.reunion.estado, EstadoReunion::EnRegistro);
    }

    #[tokio::test]
    async fn aprobar_con_el_registro_abierto_envia_la_confirmacion_en_el_acto() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        abrir_registro(&e.unidad, &reloj(), &e.ctx, r.id, Some(WEB))
            .await
            .expect("abre");
        let a = autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 1, &codigo_de(&e, &r, 1), "101001000"),
        )
        .await
        .expect("se registra");
        assert_eq!(plantillas_de_confirmacion(&e), 0);
        aprobar_autorregistro(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            a.id,
            AprobacionAutorregistro::default(),
            Some(WEB),
        )
        .await
        .expect("aprueba");
        assert_eq!(plantillas_de_confirmacion(&e), 1);
    }

    #[tokio::test]
    async fn con_otro_documento_entra_como_apoderado_y_exige_el_soporte_si_la_asamblea_lo_pide() {
        let e = entorno();
        con_documentos(&e);
        let config = ConfiguracionReunion {
            exigir_soporte_poder: true,
            ..ConfiguracionReunion::default()
        };
        let r = crear_reunion(&e.unidad, &reloj(), &e.ctx, nueva(Modalidad::Mixta, config))
            .await
            .expect("crea");
        convocar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            EnvioConvocatoriaOpciones::default(),
        )
        .await
        .expect("convoca");
        let a = autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 0, &codigo_de(&e, &r, 0), "777888999"),
        )
        .await
        .expect("se registra");
        let filas = listar_autorregistros(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("lista");
        assert!(
            !filas[0].documento_coincide,
            "la mesa ve que el documento no es el del dueño"
        );

        let sin_soporte = aprobar_autorregistro(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            a.id,
            AprobacionAutorregistro::default(),
            None,
        )
        .await
        .expect_err("falta el poder");
        assert!(matches!(sin_soporte, AppError::Validacion(_)));

        // Lo que falló no dejó nada a medias: sigue pendiente y se aprueba con el soporte.
        let soporte = Some(domain::ArchivoId::nuevo());
        let res = aprobar_autorregistro(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            a.id,
            AprobacionAutorregistro {
                soporte,
                ..AprobacionAutorregistro::default()
            },
            None,
        )
        .await
        .expect("con soporte");
        assert_eq!(
            res.asistente.bienes[0].calidad,
            domain::CalidadRepresentacion::Apoderado
        );
    }

    #[tokio::test]
    async fn la_mesa_ve_el_documento_del_representante_enmascarado() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 2, &codigo_de(&e, &r, 2), "101002000"),
        )
        .await
        .expect("se registra");
        let f = listar_autorregistros(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("lista")
            .remove(0);
        assert_eq!(f.representante_nombre.as_deref(), Some("Propietario 2"));
        assert_eq!(f.representante_documento.as_deref(), Some("****2000"));
        assert!(f.documento_coincide);
    }

    fn correccion(documento: &str) -> CorreccionAutorregistro {
        CorreccionAutorregistro {
            nombre: "Ana María Pérez".into(),
            documento: documento.into(),
            telefono: Some("3109998877".into()),
            correo: None,
        }
    }

    #[tokio::test]
    async fn la_mesa_corrige_un_registro_pendiente_y_entonces_entra_como_propietario() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        let a = autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 0, &codigo_de(&e, &r, 0), "999999999"),
        )
        .await
        .expect("se registra con un documento errado");
        let fila = |e: &Entorno| {
            let (u, c) = (e.unidad.clone(), e.ctx.clone());
            let id = r.id;
            async move {
                listar_autorregistros(&u, &reloj(), &c, id)
                    .await
                    .expect("lista")
                    .remove(0)
            }
        };
        assert!(
            !fila(&e).await.documento_coincide,
            "entraría como apoderado"
        );

        corregir_autorregistro(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            a.id,
            correccion("101000000"),
        )
        .await
        .expect("corrige");
        let f = fila(&e).await;
        assert!(f.documento_coincide, "ahora es el del propietario");
        assert_eq!(f.autorregistro.nombre, "Ana María Pérez");
        assert_eq!(f.autorregistro.telefono.as_deref(), Some("573109998877"));
        assert!(f.autorregistro.correo.is_none());

        let res = aprobar_autorregistro(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            a.id,
            AprobacionAutorregistro::default(),
            Some(WEB),
        )
        .await
        .expect("aprueba");
        assert_eq!(
            res.asistente.bienes[0].calidad,
            domain::CalidadRepresentacion::Propietario
        );
    }

    #[tokio::test]
    async fn no_se_corrige_un_registro_resuelto_ni_con_datos_invalidos_ni_sin_permiso() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        let a = autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 0, &codigo_de(&e, &r, 0), "101000000"),
        )
        .await
        .expect("se registra");

        let sin_contacto = CorreccionAutorregistro {
            telefono: None,
            correo: None,
            ..correccion("101000000")
        };
        assert!(matches!(
            corregir_autorregistro(&e.unidad, &reloj(), &e.ctx, r.id, a.id, sin_contacto).await,
            Err(AppError::Validacion(_))
        ));
        let sin_permiso = Contexto::de_cuenta(
            e.ctx.tenant_id,
            CuentaId::nuevo(),
            ConjuntoPermisos::vacio(),
        );
        assert!(matches!(
            corregir_autorregistro(
                &e.unidad,
                &reloj(),
                &sin_permiso,
                r.id,
                a.id,
                correccion("1")
            )
            .await,
            Err(AppError::SinPermiso(_))
        ));

        rechazar_autorregistro(&e.unidad, &reloj(), &e.ctx, r.id, a.id, None)
            .await
            .expect("rechaza");
        assert!(matches!(
            corregir_autorregistro(
                &e.unidad,
                &reloj(),
                &e.ctx,
                r.id,
                a.id,
                correccion("101000000")
            )
            .await,
            Err(AppError::Conflicto(_))
        ));
    }

    #[tokio::test]
    async fn rechazar_libera_el_inmueble_y_lo_resuelto_no_cambia() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        let c = codigo_de(&e, &r, 0);
        let a = autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 0, &c, "999999999"),
        )
        .await
        .expect("se registra");
        rechazar_autorregistro(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            a.id,
            Some("No es el dueño"),
        )
        .await
        .expect("rechaza");
        assert!(matches!(
            rechazar_autorregistro(&e.unidad, &reloj(), &e.ctx, r.id, a.id, None).await,
            Err(AppError::Dominio(_))
        ));
        assert!(matches!(
            aprobar_autorregistro(
                &e.unidad,
                &reloj(),
                &e.ctx,
                r.id,
                a.id,
                AprobacionAutorregistro::default(),
                None
            )
            .await,
            Err(AppError::Dominio(_))
        ));
        let estado = consultar_autorregistro(&e.unidad, &reloj(), &e.ctx, r.id, "T1-101", &c)
            .await
            .expect("consulta");
        assert_eq!(estado.estado, EstadoAutorregistro::Rechazado);
        assert_eq!(estado.motivo.as_deref(), Some("No es el dueño"));
        assert!(estado.token_papeleta.is_none());

        // El inmueble queda libre para el dueño de verdad.
        autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 0, &c, "101000000"),
        )
        .await
        .expect("vuelve a registrarse");
    }

    #[tokio::test]
    async fn aprobado_la_consulta_entrega_una_papeleta_que_reemplaza_la_anterior() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        let c = codigo_de(&e, &r, 0);
        let a = autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 0, &c, "101000000"),
        )
        .await
        .expect("se registra");
        let pendiente = consultar_autorregistro(&e.unidad, &reloj(), &e.ctx, r.id, "t1-101", &c)
            .await
            .expect("pendiente");
        assert_eq!(pendiente.estado, EstadoAutorregistro::Pendiente);
        assert!(pendiente.token_papeleta.is_none());

        aprobar_autorregistro(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            a.id,
            AprobacionAutorregistro::default(),
            None,
        )
        .await
        .expect("aprueba");
        let uno = consultar_autorregistro(&e.unidad, &reloj(), &e.ctx, r.id, "T1-101", &c)
            .await
            .expect("aprobado");
        let dos = consultar_autorregistro(&e.unidad, &reloj(), &e.ctx, r.id, "T1-101", &c)
            .await
            .expect("aprobado");
        let (t1, t2) = (
            uno.token_papeleta.expect("token"),
            dos.token_papeleta.expect("token"),
        );
        assert_ne!(t1, t2);
        abrir_registro(&e.unidad, &reloj(), &e.ctx, r.id, None)
            .await
            .expect("abre");
        assert!(
            crate::casos_uso::asambleas::registro::ver_papeleta(&e.unidad, &reloj(), &e.ctx, &t1)
                .await
                .is_err(),
            "la primera ya no sirve"
        );
        crate::casos_uso::asambleas::registro::ver_papeleta(&e.unidad, &reloj(), &e.ctx, &t2)
            .await
            .expect("la última sí");
    }

    #[tokio::test]
    async fn regenerar_cambia_los_codigos_y_reinicia_los_bloqueos() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        let viejos: Vec<_> = (0..e.bienes.len()).map(|i| codigo_de(&e, &r, i)).collect();
        for _ in 0..3 {
            autorregistrar(
                &e.unidad,
                &reloj(),
                &e.ctx,
                solicitud(&r, 0, &mal(&viejos[0]), "1"),
            )
            .await
            .expect_err("falla");
        }
        let n = regenerar_codigos(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("regenera");
        assert_eq!(n as usize, e.bienes.len());
        let nuevos: Vec<_> = (0..e.bienes.len()).map(|i| codigo_de(&e, &r, i)).collect();
        assert_ne!(
            viejos, nuevos,
            "con cinco bienes de 4 dígitos es casi imposible que coincidan todos"
        );
        autorregistrar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            solicitud(&r, 0, &nuevos[0], "101000000"),
        )
        .await
        .expect("el bloqueo se reinició con los códigos nuevos");
    }

    #[tokio::test]
    async fn sin_permiso_la_mesa_no_lista_ni_aprueba_ni_regenera() {
        let e = entorno();
        let r = convocada(&e, Modalidad::Mixta).await;
        let sin = Contexto {
            permisos: ConjuntoPermisos::vacio(),
            ..Contexto::new(e.ctx.tenant_id)
        };
        assert!(matches!(
            listar_autorregistros(&e.unidad, &reloj(), &sin, r.id).await,
            Err(AppError::SinPermiso(_))
        ));
        assert!(matches!(
            regenerar_codigos(&e.unidad, &reloj(), &sin, r.id).await,
            Err(AppError::SinPermiso(_))
        ));
        let _: Option<Autorregistro> = None;
    }
}

mod registro_cerrado {
    use super::*;
    use crate::casos_uso::asambleas::registro::{
        asistentes_de_reunion, autorizaciones_de_registro, cerrar_registro, reabrir_registro,
        registrar_poder,
    };

    fn autorizacion() -> domain::AutorizacionRegistro {
        domain::AutorizacionRegistro::new("Ana Ruiz, presidenta", Some("Venía en camino"))
            .expect("válida")
    }

    /// Contexto de una cuenta que solo registra (la mesa de apoyo), sin conducir la asamblea.
    fn solo_registra(e: &Entorno) -> Contexto {
        Contexto::de_cuenta(
            e.ctx.tenant_id,
            CuentaId::nuevo(),
            [Permiso::AsambleasRegistrar].into_iter().collect(),
        )
    }

    /// Contexto de quien conduce la asamblea (la presidencia o el administrador).
    fn conduce(e: &Entorno) -> Contexto {
        Contexto::de_cuenta(
            e.ctx.tenant_id,
            CuentaId::nuevo(),
            [Permiso::AsambleasRegistrar, Permiso::AsambleasConducir]
                .into_iter()
                .collect(),
        )
    }

    async fn registrar_con(
        e: &Entorno,
        ctx: &Contexto,
        r: &Reunion,
        i: usize,
        tardio: bool,
    ) -> AppResult<ResultadoRegistro> {
        let mut reg = registro(r, e.duenos[i], vec![e.bienes[i]], vec![]);
        reg.autorizacion_tardio = tardio.then(autorizacion);
        registrar_asistente(&e.unidad, &reloj(), ctx, reg).await
    }

    #[tokio::test]
    async fn cerrar_el_registro_lo_anota_con_quien_lo_ordeno_y_se_audita() {
        let e = entorno();
        let r = en_registro(&e, ConfiguracionReunion::default()).await;
        let ctx = conduce(&e);

        let cerrada = cerrar_registro(&e.unidad, &reloj(), &ctx, r.id)
            .await
            .expect("cierra");

        assert_eq!(cerrada.registro_cerrado_en, Some(ahora()));
        assert_eq!(cerrada.registro_cerrado_por, ctx.actor_id);
        let vista = ver_reunion(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("reunión");
        assert!(vista.reunion.registro_cerrado_en.is_some());
    }

    #[tokio::test]
    async fn solo_quien_conduce_cierra_o_reabre_el_registro() {
        let e = entorno();
        let r = en_registro(&e, ConfiguracionReunion::default()).await;
        let mesa = solo_registra(&e);

        assert!(matches!(
            cerrar_registro(&e.unidad, &reloj(), &mesa, r.id).await,
            Err(AppError::SinPermiso(Permiso::AsambleasConducir))
        ));
        cerrar_registro(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("cierra");
        assert!(matches!(
            reabrir_registro(&e.unidad, &reloj(), &mesa, r.id, &autorizacion()).await,
            Err(AppError::SinPermiso(Permiso::AsambleasConducir))
        ));
    }

    #[tokio::test]
    async fn no_se_cierra_dos_veces_ni_se_reabre_lo_abierto_ni_se_cierra_una_convocada() {
        let e = entorno();
        let convocada = crear_reunion(
            &e.unidad,
            &reloj(),
            &e.ctx,
            nueva(Modalidad::Presencial, ConfiguracionReunion::default()),
        )
        .await
        .expect("crea");
        assert!(matches!(
            cerrar_registro(&e.unidad, &reloj(), &e.ctx, convocada.id).await,
            Err(AppError::Conflicto(_))
        ));

        let r = en_registro(&e, ConfiguracionReunion::default()).await;
        assert!(matches!(
            reabrir_registro(&e.unidad, &reloj(), &e.ctx, r.id, &autorizacion()).await,
            Err(AppError::Conflicto(_))
        ));
        cerrar_registro(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("cierra");
        assert!(matches!(
            cerrar_registro(&e.unidad, &reloj(), &e.ctx, r.id).await,
            Err(AppError::Conflicto(_))
        ));
        let reabierta = reabrir_registro(&e.unidad, &reloj(), &e.ctx, r.id, &autorizacion())
            .await
            .expect("reabre");
        assert!(reabierta.registro_cerrado_en.is_none());
        assert!(reabierta.registro_cerrado_por.is_none());
    }

    #[tokio::test]
    async fn el_historial_guarda_quien_autorizo_cada_reapertura_y_cada_tardio() {
        let e = entorno();
        let r = en_registro(&e, ConfiguracionReunion::default()).await;
        let mesa = conduce(&e);
        cerrar_registro(&e.unidad, &reloj(), &mesa, r.id)
            .await
            .expect("cierra");
        let asistente = registrar_con(&e, &mesa, &r, 1, true)
            .await
            .expect("tardío")
            .asistente;
        let (tardio, nombre) = (asistente.id, asistente.nombre);
        reabrir_registro(&e.unidad, &reloj(), &mesa, r.id, &autorizacion())
            .await
            .expect("reabre");
        // Con el registro abierto una autorización que sobra se ignora.
        registrar_con(&e, &mesa, &r, 2, true).await.expect("normal");

        let historial = autorizaciones_de_registro(&e.unidad, &reloj(), &solo_registra(&e), r.id)
            .await
            .expect("historial");

        assert_eq!(
            historial.iter().map(|a| a.asistente_id).collect::<Vec<_>>(),
            vec![None, Some(tardio)],
            "la reapertura (sin asistente) es la más reciente"
        );
        assert!(historial.iter().all(|a| a.autorizacion == autorizacion()));
        assert!(historial.iter().all(|a| a.registrada_por == mesa.actor_id));

        // El acta lo cuenta en orden cronológico, con el nombre del tardío.
        let acta = super::super::acta::vista_previa_acta(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("acta");
        assert_eq!(
            acta.autorizaciones
                .iter()
                .map(|a| a.motivo.clone())
                .collect::<Vec<_>>(),
            vec![
                format!("Ingreso tardío de {nombre}"),
                "Reapertura del registro".to_owned()
            ]
        );
        assert_eq!(
            acta.autorizaciones[0].autorizado_por,
            "Ana Ruiz, presidenta"
        );
        assert_eq!(
            acta.autorizaciones[0].comentario.as_deref(),
            Some("Venía en camino")
        );
    }

    #[tokio::test]
    async fn con_el_registro_cerrado_nadie_nuevo_entra_sin_autorizacion() {
        let e = entorno();
        let r = en_registro(&e, ConfiguracionReunion::default()).await;
        registrar_con(&e, &e.ctx, &r, 0, false)
            .await
            .expect("registra antes del cierre");
        cerrar_registro(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("cierra");

        let err = registrar_con(&e, &e.ctx, &r, 1, false).await;

        assert!(matches!(err, Err(AppError::Conflicto(_))), "{err:?}");
        let asistentes = asistentes_de_reunion(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("lista");
        assert_eq!(asistentes.len(), 1, "el rechazado no deja rastro");
    }

    #[tokio::test]
    async fn el_ingreso_tardio_exige_conducir_y_queda_marcado_con_quien_lo_aprobo() {
        let e = entorno();
        let r = en_registro(&e, ConfiguracionReunion::default()).await;
        cerrar_registro(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("cierra");
        let mesa = solo_registra(&e);
        let presidencia = conduce(&e);

        let sin_permiso = registrar_con(&e, &mesa, &r, 1, true).await;
        assert!(matches!(
            sin_permiso,
            Err(AppError::SinPermiso(Permiso::AsambleasConducir))
        ));

        let res = registrar_con(&e, &presidencia, &r, 1, true)
            .await
            .expect("el tardío entra");

        assert!(res.asistente.presente, "cuenta para el quórum");
        assert_eq!(res.asistente.tardio_en, Some(ahora()));
        assert_eq!(res.asistente.tardio_registrado_por, presidencia.actor_id);
        let lista = asistentes_de_reunion(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("lista");
        assert_eq!(
            lista[0].asistente.tardio_autorizado_por.as_deref(),
            Some("Ana Ruiz, presidenta"),
            "quien autoriza es la persona escrita, no la cuenta de la mesa"
        );
        assert_eq!(
            lista[0].asistente.tardio_comentario.as_deref(),
            Some("Venía en camino")
        );
        let vista = ver_reunion(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("reunión");
        assert!(
            vista.reunion.registro_cerrado_en.is_some(),
            "el registro sigue cerrado para los demás"
        );
        let otro = registrar_con(&e, &e.ctx, &r, 2, false).await;
        assert!(matches!(otro, Err(AppError::Conflicto(_))));
    }

    #[tokio::test]
    async fn quien_entro_antes_del_cierre_reingresa_sin_ser_tardio() {
        let e = entorno();
        let r = en_registro(&e, ConfiguracionReunion::default()).await;
        let a = registrar_con(&e, &e.ctx, &r, 0, false)
            .await
            .expect("registra")
            .asistente
            .id;
        registrar_salida(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            a,
            MotivoSalida::SeRetiro,
            None,
        )
        .await
        .expect("sale");
        cerrar_registro(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("cierra");

        let vuelve = registrar_reingreso(&e.unidad, &reloj(), &e.ctx, r.id, a, None)
            .await
            .expect("reingresa sin autorización");

        assert!(vuelve.presente);
        assert!(vuelve.tardio_en.is_none());
    }

    #[tokio::test]
    async fn un_prerregistrado_que_nunca_estuvo_presente_es_tardio_al_ingresar_con_el_registro_cerrado()
     {
        let e = entorno();
        let r = en_registro(&e, ConfiguracionReunion::default()).await;
        let mut reg = registro(&r, e.duenos[1], vec![e.bienes[1]], vec![]);
        reg.metodo = MetodoRegistro::Prerregistro;
        let a = registrar_asistente(&e.unidad, &reloj(), &e.ctx, reg)
            .await
            .expect("prerregistra")
            .asistente
            .id;
        cerrar_registro(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("cierra");

        let sin = registrar_reingreso(&e.unidad, &reloj(), &e.ctx, r.id, a, None).await;
        assert!(matches!(sin, Err(AppError::Conflicto(_))), "{sin:?}");

        let presidencia = conduce(&e);
        let entra = registrar_reingreso(
            &e.unidad,
            &reloj(),
            &presidencia,
            r.id,
            a,
            Some(autorizacion()),
        )
        .await
        .expect("la mesa lo autoriza");
        assert!(entra.presente);
        assert_eq!(entra.tardio_registrado_por, presidencia.actor_id);
    }

    #[tokio::test]
    async fn con_el_registro_cerrado_un_asistente_no_suma_bienes_ni_con_autorizacion() {
        let e = entorno();
        let r = en_registro(&e, ConfiguracionReunion::default()).await;
        let a = registrar_con(&e, &e.ctx, &r, 0, false)
            .await
            .expect("registra")
            .asistente
            .id;
        cerrar_registro(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("cierra");
        let presidencia = conduce(&e);
        let poder = || PoderRecibido {
            bien_privado_id: e.bienes[1],
            soporte_archivo_id: None,
            soporte_aparte: false,
        };

        let por_poder = registrar_poder(&e.unidad, &reloj(), &presidencia, r.id, a, poder()).await;
        assert!(
            matches!(por_poder, Err(AppError::Conflicto(_))),
            "{por_poder:?}"
        );
        let mut otra_vez = registro(&r, e.duenos[0], vec![], vec![e.bienes[1]]);
        otra_vez.autorizacion_tardio = Some(autorizacion());
        let por_registro = registrar_asistente(&e.unidad, &reloj(), &presidencia, otra_vez).await;
        assert!(
            matches!(por_registro, Err(AppError::Conflicto(_))),
            "{por_registro:?}"
        );
        let lista = asistentes_de_reunion(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("lista");
        assert_eq!(lista[0].asistente.bienes.len(), 1);
        assert!(lista[0].asistente.tardio_en.is_none());

        reabrir_registro(&e.unidad, &reloj(), &presidencia, r.id, &autorizacion())
            .await
            .expect("reabre");
        let con = registrar_poder(&e.unidad, &reloj(), &presidencia, r.id, a, poder())
            .await
            .expect("reabierto, suma el bien");
        assert_eq!(con.bienes.len(), 2);
    }

    #[tokio::test]
    async fn la_papeleta_virtual_de_quien_nunca_entro_no_abre_un_registro_cerrado() {
        let e = entorno();
        let r =
            en_registro_modalidad(&e, Modalidad::Virtual, ConfiguracionReunion::default()).await;
        let token = registrar_con(&e, &e.ctx, &r, 0, false)
            .await
            .expect("prerregistra")
            .token_papeleta
            .expect("token");
        cerrar_registro(&e.unidad, &reloj(), &e.ctx, r.id)
            .await
            .expect("cierra");

        let err =
            super::super::registro::ingresar_con_papeleta(&e.unidad, &reloj(), &e.ctx, &token)
                .await;

        assert!(matches!(err, Err(AppError::Conflicto(_))), "{err:?}");
    }
}

mod videos {
    use domain::{Almacen, NombreArchivo, Permiso};

    use super::*;
    use crate::{
        casos_uso::asambleas::videos::{
            VideoSubido, agregar_video_url, listar_videos, quitar_video, subir_video,
        },
        puertos::{archivos::memoria::AlmacenEnMemoria, asambleas::OrigenVideo},
    };

    fn mp4() -> Vec<u8> {
        [&[0, 0, 0, 0x18][..], b"ftypisom", &[0; 16][..]].concat()
    }

    fn nombre() -> NombreArchivo {
        NombreArchivo::new("bienvenida.mp4").expect("nombre")
    }

    #[tokio::test]
    async fn sube_un_video_del_servidor_y_la_lista_trae_su_enlace_firmado() {
        let e = entorno();
        let almacen = AlmacenEnMemoria::new(Almacen::Local);
        let r = en_registro(&e, ConfiguracionReunion::default()).await;

        let v = subir_video(
            &e.unidad,
            &almacen,
            &reloj(),
            &e.ctx,
            r.id,
            VideoSubido {
                titulo: " Bienvenida ".into(),
                nombre_original: nombre(),
                contenido: mp4(),
            },
        )
        .await
        .expect("sube");

        assert_eq!((v.orden, v.titulo.as_str()), (1, "Bienvenida"));
        assert!(matches!(v.origen, OrigenVideo::Archivo(_)));
        assert_eq!(almacen.claves().len(), 1, "los bytes quedan en el almacén");
        let lista = listar_videos(&e.unidad, &almacen, &reloj(), &e.ctx, r.id)
            .await
            .expect("lista");
        assert_eq!(lista.len(), 1);
        assert!(lista[0].url.starts_with("memoria://"));
        assert_eq!(lista[0].tamano_bytes, Some(mp4().len() as u64));
    }

    #[tokio::test]
    async fn solo_se_admiten_videos_mp4_o_webm_del_tamano_permitido() {
        let e = entorno();
        let almacen = AlmacenEnMemoria::new(Almacen::Local);
        let r = en_registro(&e, ConfiguracionReunion::default()).await;

        for malo in [b"%PDF-1.7\n".to_vec(), Vec::new()] {
            let err = subir_video(
                &e.unidad,
                &almacen,
                &reloj(),
                &e.ctx,
                r.id,
                VideoSubido {
                    titulo: "Uno".into(),
                    nombre_original: nombre(),
                    contenido: malo,
                },
            )
            .await;
            assert!(matches!(err, Err(AppError::Dominio(_))), "{err:?}");
        }
        assert!(
            almacen.claves().is_empty(),
            "nada se guarda si el contenido no vale"
        );
    }

    #[tokio::test]
    async fn agrega_videos_por_url_en_orden_y_rechaza_las_que_no_son_http() {
        let e = entorno();
        let r = en_registro(&e, ConfiguracionReunion::default()).await;

        let a = agregar_video_url(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            "Uno",
            "https://medios.ph.co/a.mp4",
        )
        .await
        .expect("agrega");
        let b = agregar_video_url(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            "Dos",
            "http://10.0.0.5/b.webm",
        )
        .await
        .expect("agrega");
        assert_eq!((a.orden, b.orden), (1, 2));

        for mala in [
            "javascript:alert(1)",
            "https://u:p@x.co/v.mp4",
            "x.co/v.mp4",
        ] {
            let err = agregar_video_url(&e.unidad, &reloj(), &e.ctx, r.id, "Malo", mala).await;
            assert!(matches!(err, Err(AppError::Dominio(_))), "{mala}: {err:?}");
        }
        let almacen = AlmacenEnMemoria::new(Almacen::Local);
        let lista = listar_videos(&e.unidad, &almacen, &reloj(), &e.ctx, r.id)
            .await
            .expect("lista");
        assert_eq!(
            lista.iter().map(|v| v.url.as_str()).collect::<Vec<_>>(),
            ["https://medios.ph.co/a.mp4", "http://10.0.0.5/b.webm"]
        );
        assert!(lista.iter().all(|v| v.tamano_bytes.is_none()));
    }

    #[tokio::test]
    async fn la_lista_admite_hasta_cinco_videos_y_quitar_libera_un_lugar() {
        let e = entorno();
        let r = en_registro(&e, ConfiguracionReunion::default()).await;
        let mut ultimo = None;
        for i in 1..=5 {
            ultimo = Some(
                agregar_video_url(
                    &e.unidad,
                    &reloj(),
                    &e.ctx,
                    r.id,
                    &format!("V{i}"),
                    &format!("https://x.co/{i}.mp4"),
                )
                .await
                .expect("agrega"),
            );
        }
        let sexto = agregar_video_url(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            "V6",
            "https://x.co/6.mp4",
        )
        .await;
        assert!(matches!(sexto, Err(AppError::Conflicto(_))));

        quitar_video(&e.unidad, &reloj(), &e.ctx, r.id, ultimo.expect("uno").id)
            .await
            .expect("quita");
        let v = agregar_video_url(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            "V6",
            "https://x.co/6.mp4",
        )
        .await
        .expect("hay lugar");
        assert_eq!(v.orden, 5);
        let otra = quitar_video(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            domain::VideoReunionId::nuevo(),
        )
        .await;
        assert!(matches!(otra, Err(AppError::NoEncontrado(_))));
    }

    #[tokio::test]
    async fn preparar_exige_convocar_ver_exige_ver_y_una_reunion_cerrada_no_admite_videos() {
        let e = entorno();
        let almacen = AlmacenEnMemoria::new(Almacen::Local);
        let r = en_registro(&e, ConfiguracionReunion::default()).await;
        let solo_ver = Contexto::de_cuenta(
            e.ctx.tenant_id,
            CuentaId::nuevo(),
            [Permiso::AsambleasVer].into_iter().collect(),
        );

        assert!(matches!(
            agregar_video_url(
                &e.unidad,
                &reloj(),
                &solo_ver,
                r.id,
                "Uno",
                "https://x.co/a.mp4"
            )
            .await,
            Err(AppError::SinPermiso(Permiso::AsambleasConvocar))
        ));
        assert!(matches!(
            subir_video(
                &e.unidad,
                &almacen,
                &reloj(),
                &solo_ver,
                r.id,
                VideoSubido {
                    titulo: "Uno".into(),
                    nombre_original: nombre(),
                    contenido: mp4()
                }
            )
            .await,
            Err(AppError::SinPermiso(Permiso::AsambleasConvocar))
        ));
        assert!(
            listar_videos(&e.unidad, &almacen, &reloj(), &solo_ver, r.id)
                .await
                .is_ok()
        );
        let sin_nada = Contexto::de_cuenta(
            e.ctx.tenant_id,
            CuentaId::nuevo(),
            ConjuntoPermisos::vacio(),
        );
        assert!(matches!(
            listar_videos(&e.unidad, &almacen, &reloj(), &sin_nada, r.id).await,
            Err(AppError::SinPermiso(Permiso::AsambleasVer))
        ));

        crate::casos_uso::asambleas::reuniones::cancelar(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            "prueba",
        )
        .await
        .expect("cancela");
        let err = agregar_video_url(
            &e.unidad,
            &reloj(),
            &e.ctx,
            r.id,
            "Uno",
            "https://x.co/a.mp4",
        )
        .await;
        assert!(matches!(err, Err(AppError::Conflicto(_))));
        assert!(almacen.claves().is_empty());
    }
}
