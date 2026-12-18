//! Caso de uso: despachar un lote del outbox (lo ejecuta en bucle el worker del gateway).
//!
//! Despacha los canales **correo**, **WhatsApp** y **push** que estén configurados: solo reclama
//! los canales que sabe enviar, así los mensajes de un canal sin configurar siguen pendientes.
//! Un push con token inválido no se reintenta: se desvía a su respaldo de WhatsApp.

use crate::{
    AppResult,
    outbox::{Canal, MensajeOutbox, PoliticaReintentos},
    puertos::{
        ColaSalida, EnvioCorreo, EnvioPush, LoteSalida, MensajePendiente, Mensajeria,
        acceso::ErrorPush,
    },
};

/// Adaptadores de envío configurados (`None` = canal desactivado).
#[derive(Debug)]
pub struct Despachadores<'a, E, M, P> {
    pub correo: Option<&'a E>,
    pub whatsapp: Option<&'a M>,
    pub push: Option<&'a P>,
}

impl<E, M, P> Despachadores<'_, E, M, P> {
    /// Canales que se pueden enviar.
    pub fn canales(&self) -> Vec<Canal> {
        let mut c = Vec::new();
        if self.correo.is_some() {
            c.push(Canal::Correo);
        }
        if self.whatsapp.is_some() {
            c.push(Canal::WhatsApp);
        }
        if self.push.is_some() {
            c.push(Canal::Push);
        }
        c
    }
}

/// Resultado de un lote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResumenDespacho {
    pub enviados: usize,
    /// Intentos fallidos (se reintentarán o quedaron `fallido` si agotaron los intentos).
    pub fallidos: usize,
    /// Push con token inválido desviados a su respaldo de WhatsApp.
    pub desviados: usize,
}

impl ResumenDespacho {
    /// ¿El lote vino vacío? El worker lo usa para esperar antes de volver a consultar.
    pub const fn vacio(self) -> bool {
        self.enviados == 0 && self.fallidos == 0 && self.desviados == 0
    }
}

/// Reclama hasta `limite` mensajes, los envía y registra el resultado de cada uno.
///
/// Un fallo de envío **no** aborta el lote: se registra como intento fallido con la espera
/// de [`PoliticaReintentos`] y se sigue con el siguiente mensaje.
///
/// # Errors
///
/// Solo errores de la cola (base de datos); en ese caso el lote se revierte y los mensajes
/// vuelven a quedar pendientes.
pub async fn despachar_lote<C, E, M, P>(
    cola: &C,
    envios: &Despachadores<'_, E, M, P>,
    politica: PoliticaReintentos,
    limite: u32,
) -> AppResult<ResumenDespacho>
where
    C: ColaSalida,
    E: EnvioCorreo,
    M: Mensajeria,
    P: EnvioPush,
{
    let canales = envios.canales();
    if canales.is_empty() {
        return Ok(ResumenDespacho::default());
    }
    let mut lote = cola.reclamar(&canales, limite).await?;
    let mut resumen = ResumenDespacho::default();

    for pendiente in lote.tomar_mensajes() {
        let MensajePendiente {
            id,
            tenant_id,
            intentos,
            mensaje,
        } = pendiente;

        let envio = match (mensaje, envios.correo, envios.whatsapp) {
            (Ok(MensajeOutbox::Correo(c)), Some(correo), _) => {
                correo.enviar(&c).await.map_err(|e| e.to_string())
            }
            (Ok(MensajeOutbox::WhatsApp(m)), _, Some(wa)) => {
                wa.enviar(&m).await.map(Some).map_err(|e| e.to_string())
            }
            (Ok(MensajeOutbox::Push(n)), ..) if envios.push.is_some() => {
                let Some(push) = envios.push else { continue };
                match push.enviar(&n).await {
                    Ok(referencia) => Ok(Some(referencia)),
                    Err(ErrorPush::TokenInvalido) => {
                        lote.desviar_push(id, n.respaldo).await?;
                        resumen.desviados += 1;
                        tracing::info!(outbox_id = id, tenant_id = ?tenant_id, "token push inválido: aviso desviado a WhatsApp");
                        continue;
                    }
                    Err(e) => Err(e.to_string()),
                }
            }
            (Ok(otro), ..) => Err(format!("canal {} sin despachador", otro.canal().as_str())),
            (Err(e), ..) => {
                // Payload ilegible: reintentar no lo arreglará.
                lote.marcar_fallido(id, format!("payload inválido: {e}"), politica.espera(0), 1)
                    .await?;
                resumen.fallidos += 1;
                tracing::error!(outbox_id = id, tenant_id = ?tenant_id, "mensaje del outbox con payload inválido");
                continue;
            }
        };

        match envio {
            Ok(referencia) => {
                lote.marcar_enviado(id, referencia).await?;
                resumen.enviados += 1;
            }
            Err(error) => {
                // El texto del error puede incluir el destino (dato personal): va a la fila del
                // outbox, no a los logs.
                lote.marcar_fallido(id, error, politica.espera(intentos), politica.max_intentos)
                    .await?;
                resumen.fallidos += 1;
                tracing::warn!(outbox_id = id, tenant_id = ?tenant_id, intentos = intentos + 1, "envío fallido; se reintentará");
            }
        }
    }

    lote.confirmar().await?;
    Ok(resumen)
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

    use domain::{DireccionCorreo, TenantId};

    use super::*;
    use crate::{
        AppError,
        puertos::{
            acceso::NotificacionPush,
            correo::CorreoSaliente,
            mensajeria::{ContenidoSaliente, MensajeSaliente},
        },
    };

    #[derive(Debug, Clone, PartialEq)]
    enum Marca {
        Enviado(i64, Option<String>),
        Fallido(i64, Duration, u32),
        Desviado(i64, bool),
    }

    #[derive(Default, Clone)]
    struct Registro {
        canales: Arc<Mutex<Vec<Canal>>>,
        marcas: Arc<Mutex<Vec<Marca>>>,
        confirmado: Arc<Mutex<bool>>,
    }

    struct ColaFalsa {
        mensajes: Mutex<Vec<MensajePendiente>>,
        registro: Registro,
    }

    struct LoteFalso {
        mensajes: Vec<MensajePendiente>,
        marcas: Vec<Marca>,
        registro: Registro,
    }

    impl ColaSalida for ColaFalsa {
        type Lote = LoteFalso;

        async fn reclamar(&self, canales: &[Canal], _limite: u32) -> AppResult<LoteFalso> {
            self.registro
                .canales
                .lock()
                .expect("mutex")
                .extend_from_slice(canales);
            Ok(LoteFalso {
                mensajes: std::mem::take(&mut *self.mensajes.lock().expect("mutex")),
                marcas: Vec::new(),
                registro: self.registro.clone(),
            })
        }
    }

    impl LoteSalida for LoteFalso {
        fn tomar_mensajes(&mut self) -> Vec<MensajePendiente> {
            std::mem::take(&mut self.mensajes)
        }

        async fn marcar_enviado(&mut self, id: i64, referencia: Option<String>) -> AppResult<()> {
            self.marcas.push(Marca::Enviado(id, referencia));
            Ok(())
        }

        async fn marcar_fallido(
            &mut self,
            id: i64,
            _error: String,
            espera: Duration,
            max_intentos: u32,
        ) -> AppResult<()> {
            self.marcas.push(Marca::Fallido(id, espera, max_intentos));
            Ok(())
        }

        async fn desviar_push(
            &mut self,
            id: i64,
            respaldo: Option<MensajeSaliente>,
        ) -> AppResult<()> {
            self.marcas.push(Marca::Desviado(id, respaldo.is_some()));
            Ok(())
        }

        async fn confirmar(self) -> AppResult<()> {
            self.registro
                .marcas
                .lock()
                .expect("mutex")
                .extend(self.marcas);
            *self.registro.confirmado.lock().expect("mutex") = true;
            Ok(())
        }
    }

    /// Falla con los correos dirigidos a `falla@…`.
    struct CorreoFalso;

    impl EnvioCorreo for CorreoFalso {
        async fn enviar(&self, correo: &CorreoSaliente) -> AppResult<Option<String>> {
            if correo.para.as_str().starts_with("falla@") {
                Err(AppError::Validacion("buzón rechazado".into()))
            } else {
                Ok(Some(format!("ref-{}", correo.asunto)))
            }
        }
    }

    struct WhatsappFalso;

    impl Mensajeria for WhatsappFalso {
        async fn enviar(&self, m: &MensajeSaliente) -> AppResult<String> {
            Ok(format!("wamid.{}", m.telefono))
        }

        async fn descargar_media(
            &self,
            _media_id: &str,
        ) -> AppResult<crate::puertos::mensajeria::MediaDescargada> {
            Err(AppError::Validacion("sin media".into()))
        }
    }

    /// Tokens que empiezan por `viejo` son inválidos; por `caido`, falla temporal.
    struct PushFalso;

    impl EnvioPush for PushFalso {
        async fn enviar(&self, n: &NotificacionPush) -> Result<String, ErrorPush> {
            if n.token.starts_with("viejo") {
                Err(ErrorPush::TokenInvalido)
            } else if n.token.starts_with("caido") {
                Err(ErrorPush::Temporal("503".into()))
            } else {
                Ok(format!("fcm-{}", n.token))
            }
        }
    }

    fn push(id: i64, token: &str, respaldo: bool) -> MensajePendiente {
        MensajePendiente {
            id,
            tenant_id: Some(TenantId::nuevo()),
            intentos: 0,
            mensaje: Ok(MensajeOutbox::Push(NotificacionPush {
                token: token.into(),
                titulo: "Visita".into(),
                cuerpo: "Lo buscan en portería".into(),
                datos: Default::default(),
                respaldo: respaldo.then(|| MensajeSaliente {
                    linea: "1".into(),
                    telefono: "573001112233".into(),
                    contenido: ContenidoSaliente::Texto { cuerpo: "x".into() },
                }),
            })),
        }
    }

    #[tokio::test]
    async fn push_con_token_invalido_se_desvia_a_whatsapp() {
        let registro = Registro::default();
        let cola = ColaFalsa {
            mensajes: Mutex::new(vec![
                push(1, "bueno", true),
                push(2, "viejo", true),
                push(3, "caido", false),
            ]),
            registro: registro.clone(),
        };
        let envios = Despachadores {
            correo: None::<&CorreoFalso>,
            whatsapp: None::<&WhatsappFalso>,
            push: Some(&PushFalso),
        };

        let resumen = despachar_lote(&cola, &envios, PoliticaReintentos::default(), 10)
            .await
            .expect("lote");

        assert_eq!(
            (resumen.enviados, resumen.desviados, resumen.fallidos),
            (1, 1, 1)
        );
        assert_eq!(*registro.canales.lock().expect("mutex"), vec![Canal::Push]);
        let marcas = registro.marcas.lock().expect("mutex").clone();
        assert_eq!(marcas[0], Marca::Enviado(1, Some("fcm-bueno".into())));
        assert_eq!(marcas[1], Marca::Desviado(2, true));
        assert!(
            matches!(marcas[2], Marca::Fallido(3, _, _)),
            "falla temporal: se reintenta"
        );
    }

    fn correo(id: i64, para: &str, intentos: u32) -> MensajePendiente {
        MensajePendiente {
            id,
            tenant_id: Some(TenantId::nuevo()),
            intentos,
            mensaje: Ok(MensajeOutbox::Correo(CorreoSaliente {
                remitente: None,
                para: DireccionCorreo::new(para).expect("válida"),
                asunto: id.to_string(),
                texto: "Texto".into(),
                html: None,
                adjuntos: Vec::new(),
            })),
        }
    }

    async fn despachar(mensajes: Vec<MensajePendiente>) -> (ResumenDespacho, Registro) {
        let registro = Registro::default();
        let cola = ColaFalsa {
            mensajes: Mutex::new(mensajes),
            registro: registro.clone(),
        };
        let envios = Despachadores {
            correo: Some(&CorreoFalso),
            whatsapp: None::<&WhatsappFalso>,
            push: None::<&PushFalso>,
        };
        let resumen = despachar_lote(&cola, &envios, PoliticaReintentos::default(), 10)
            .await
            .expect("el lote se procesa");
        (resumen, registro)
    }

    #[tokio::test]
    async fn solo_reclama_los_canales_que_sabe_enviar() {
        let (resumen, registro) = despachar(vec![]).await;

        assert!(resumen.vacio());
        assert_eq!(
            *registro.canales.lock().expect("mutex"),
            vec![Canal::Correo]
        );
        assert!(*registro.confirmado.lock().expect("mutex"));
    }

    #[tokio::test]
    async fn envia_y_marca_con_la_referencia_del_proveedor() {
        let (resumen, registro) = despachar(vec![correo(1, "ok@b.co", 0)]).await;

        assert_eq!(
            resumen,
            ResumenDespacho {
                enviados: 1,
                fallidos: 0,
                desviados: 0
            }
        );
        assert_eq!(
            *registro.marcas.lock().expect("mutex"),
            vec![Marca::Enviado(1, Some("ref-1".into()))]
        );
    }

    #[tokio::test]
    async fn un_fallo_se_reintenta_con_espera_creciente_sin_detener_el_lote() {
        let (resumen, registro) =
            despachar(vec![correo(1, "falla@b.co", 2), correo(2, "ok@b.co", 0)]).await;

        assert_eq!(
            resumen,
            ResumenDespacho {
                enviados: 1,
                fallidos: 1,
                desviados: 0
            }
        );
        assert_eq!(
            *registro.marcas.lock().expect("mutex"),
            vec![
                Marca::Fallido(1, Duration::from_secs(120), 8),
                Marca::Enviado(2, Some("ref-2".into())),
            ]
        );
    }

    #[tokio::test]
    async fn payload_invalido_queda_fallido_sin_reintentos() {
        let roto = MensajePendiente {
            id: 7,
            tenant_id: Some(TenantId::nuevo()),
            intentos: 0,
            mensaje: Err("formato desconocido".into()),
        };

        let (resumen, registro) = despachar(vec![roto]).await;

        assert_eq!(resumen.fallidos, 1);
        assert!(matches!(
            registro.marcas.lock().expect("mutex")[0],
            Marca::Fallido(7, _, 1)
        ));
    }

    #[tokio::test]
    async fn con_whatsapp_reclama_ambos_canales_y_envia() {
        let registro = Registro::default();
        let cola = ColaFalsa {
            mensajes: Mutex::new(vec![MensajePendiente {
                id: 4,
                tenant_id: None,
                intentos: 0,
                mensaje: Ok(MensajeOutbox::WhatsApp(MensajeSaliente {
                    linea: "1".into(),
                    telefono: "573001112233".into(),
                    contenido: ContenidoSaliente::Texto { cuerpo: "x".into() },
                })),
            }]),
            registro: registro.clone(),
        };
        let envios = Despachadores {
            correo: Some(&CorreoFalso),
            whatsapp: Some(&WhatsappFalso),
            push: None::<&PushFalso>,
        };

        let resumen = despachar_lote(&cola, &envios, PoliticaReintentos::default(), 10)
            .await
            .expect("lote");

        assert_eq!(resumen.enviados, 1);
        assert_eq!(
            *registro.canales.lock().expect("mutex"),
            vec![Canal::Correo, Canal::WhatsApp]
        );
        assert_eq!(
            *registro.marcas.lock().expect("mutex"),
            vec![Marca::Enviado(4, Some("wamid.573001112233".into()))]
        );
    }

    #[tokio::test]
    async fn canal_sin_despachador_se_registra_como_fallo() {
        let whatsapp = MensajePendiente {
            id: 3,
            tenant_id: Some(TenantId::nuevo()),
            intentos: 0,
            mensaje: Ok(MensajeOutbox::WhatsApp(MensajeSaliente {
                linea: "1".into(),
                telefono: "573001112233".into(),
                contenido: ContenidoSaliente::Texto { cuerpo: "x".into() },
            })),
        };

        let (resumen, _) = despachar(vec![whatsapp]).await;

        assert_eq!(resumen.fallidos, 1);
    }
}
