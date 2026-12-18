//! Envío de correo desde el gateway con un tope de mensajes por minuto.
//!
//! Los proveedores de correo (Gmail, Outlook…) juzgan la reputación de la IP de envío por el
//! ritmo: una ráfaga de cientos de mensajes desde un servidor sin historial se rechaza o va a
//! spam. El tope reparte los envíos de forma pareja; el outbox guarda lo que no ha salido, así
//! que el tope solo alarga el tiempo total, no pierde mensajes.

use std::{sync::Arc, time::Duration};

use application::{
    AppResult,
    puertos::{EnvioCorreo, correo::CorreoSaliente},
};

use crate::mensajeria::Ritmo;

/// Clave única del ritmo: el tope es del servidor de correo, no de cada destinatario.
const CLAVE: &str = "correo";

/// Un [`EnvioCorreo`] que espacia los envíos para no pasar de `max_por_minuto`.
#[derive(Debug)]
pub struct CorreoConTope<E> {
    interno: E,
    ritmo: Option<Arc<Ritmo>>,
}

impl<E> CorreoConTope<E> {
    /// Envuelve `interno`; `max_por_minuto = 0` deja los envíos sin tope.
    pub fn new(interno: E, max_por_minuto: u32) -> Self {
        let ritmo = (max_por_minuto > 0).then(|| {
            Arc::new(Ritmo::con_intervalo(
                Duration::from_secs(60) / max_por_minuto,
            ))
        });
        Self { interno, ritmo }
    }
}

impl<E: EnvioCorreo> EnvioCorreo for CorreoConTope<E> {
    async fn enviar(&self, correo: &CorreoSaliente) -> AppResult<Option<String>> {
        if let Some(ritmo) = &self.ritmo {
            ritmo.esperar_turno(CLAVE).await;
        }
        self.interno.enviar(correo).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::time::Instant;

    use super::*;

    #[derive(Default)]
    struct Contador(AtomicUsize);

    impl EnvioCorreo for Contador {
        async fn enviar(&self, _c: &CorreoSaliente) -> AppResult<Option<String>> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(None)
        }
    }

    fn correo() -> CorreoSaliente {
        serde_json::from_value(serde_json::json!({
            "para": "a@b.co", "asunto": "x", "texto": "x", "html": null
        }))
        .expect("correo válido")
    }

    #[tokio::test(start_paused = true)]
    async fn con_tope_de_treinta_por_minuto_espacia_dos_segundos_cada_envio() {
        let envio = CorreoConTope::new(Contador::default(), 30);
        let inicio = Instant::now();
        for _ in 0..4 {
            envio.enviar(&correo()).await.expect("se envía");
        }
        assert_eq!(Instant::now() - inicio, Duration::from_secs(6));
        assert_eq!(envio.interno.0.load(Ordering::SeqCst), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn con_cero_no_hay_tope() {
        let envio = CorreoConTope::new(Contador::default(), 0);
        let inicio = Instant::now();
        for _ in 0..100 {
            envio.enviar(&correo()).await.expect("se envía");
        }
        assert_eq!(Instant::now(), inicio);
    }
}
