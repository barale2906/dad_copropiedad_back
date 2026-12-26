//! Registro de asistentes que no pasan por la mesa (asambleas remotas y mixtas): el **código de
//! registro** de cada bien privado y el **autorregistro** que la mesa valida.
//!
//! El código es una clave corta de un solo bien en una sola asamblea (se genera al convocar):
//! no es único entre bienes ni entre copropiedades, porque siempre se valida contra el par
//! (asamblea, bien). Su baja entropía se compensa con el límite de intentos: tres fallos bloquean
//! el bien 15 minutos. Rust puro, sin IO: quien llama pasa la hora.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::{DominioError, Modalidad};

/// Fallos seguidos que bloquean el código de un bien.
pub const MAX_INTENTOS: u32 = 3;

/// Minutos que dura el bloqueo.
pub const BLOQUEO_MINUTOS: i64 = 15;

/// Dígitos del código según los bienes del padrón: 4 siempre y 5 a partir de 10.000 bienes.
pub const fn digitos_codigo(bienes: usize) -> usize {
    if bienes >= 10_000 { 5 } else { 4 }
}

/// Estado del código de un bien tal como lo guarda el sistema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EstadoCodigo {
    /// El código (solo dígitos).
    pub codigo: String,
    /// Fallos seguidos desde el último acierto o bloqueo.
    pub intentos_fallidos: u32,
    /// Hasta cuándo está bloqueado, si lo está.
    pub bloqueado_hasta: Option<DateTime<Utc>>,
}

/// Resultado de comparar el código que escribió la persona.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultadoIntento {
    /// Coincide: se reinician los intentos.
    Correcto,
    /// No coincide. Si llegó al máximo, queda bloqueado y los fallos se reinician.
    Incorrecto {
        /// Fallos seguidos que quedan guardados.
        intentos_fallidos: u32,
        /// Hasta cuándo queda bloqueado, si este fallo fue el último permitido.
        bloqueado_hasta: Option<DateTime<Utc>>,
    },
    /// Estaba bloqueado: ni el código correcto sirve hasta esa hora.
    Bloqueado {
        /// Hasta cuándo.
        hasta: DateTime<Utc>,
    },
}

impl EstadoCodigo {
    /// Compara `ingresado` con el código y decide el resultado y el nuevo contador.
    pub fn evaluar(&self, ingresado: &str, ahora: DateTime<Utc>) -> ResultadoIntento {
        if let Some(hasta) = self.bloqueado_hasta
            && hasta > ahora
        {
            return ResultadoIntento::Bloqueado { hasta };
        }
        if iguales(self.codigo.as_bytes(), ingresado.trim().as_bytes()) {
            return ResultadoIntento::Correcto;
        }
        // Un bloqueo vencido empieza la cuenta de cero.
        let previos = if self.bloqueado_hasta.is_some() {
            0
        } else {
            self.intentos_fallidos
        };
        let fallos = previos + 1;
        if fallos >= MAX_INTENTOS {
            ResultadoIntento::Incorrecto {
                intentos_fallidos: 0,
                bloqueado_hasta: Some(ahora + Duration::minutes(BLOQUEO_MINUTOS)),
            }
        } else {
            ResultadoIntento::Incorrecto {
                intentos_fallidos: fallos,
                bloqueado_hasta: None,
            }
        }
    }
}

/// Comparación sin cortar en el primer byte distinto.
fn iguales(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Estado de un autorregistro.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EstadoAutorregistro {
    /// La persona se registró y la mesa todavía no lo valida.
    Pendiente,
    /// La mesa lo validó: la persona ya es asistente.
    Aprobado,
    /// La mesa lo descartó; el bien queda libre para otro registro.
    Rechazado,
}

enum_texto!(EstadoAutorregistro {
    Pendiente => "pendiente",
    Aprobado => "aprobado",
    Rechazado => "rechazado",
});

impl EstadoAutorregistro {
    /// Solo un autorregistro pendiente se resuelve; lo resuelto no cambia.
    ///
    /// # Errors
    ///
    /// [`DominioError::TransicionInvalida`] si no está permitida.
    pub fn transicionar(self, hacia: Self) -> Result<Self, DominioError> {
        use EstadoAutorregistro::{Aprobado, Pendiente, Rechazado};
        match (self, hacia) {
            (Pendiente, Aprobado | Rechazado) => Ok(hacia),
            _ => Err(DominioError::TransicionInvalida {
                entidad: "autorregistro",
                desde: self.as_str(),
                hacia: hacia.as_str(),
            }),
        }
    }
}

/// Cómo asistirá la persona a la asamblea para la que adelanta su registro.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormaAsistencia {
    /// Llega al lugar de la reunión: cuenta para el quórum cuando la mesa la recibe.
    Salon,
    /// Se conecta: cuenta para el quórum cuando registra su ingreso con la papeleta.
    Videollamada,
}

enum_texto!(FormaAsistencia {
    Salon => "salon",
    Videollamada => "videollamada",
});

impl FormaAsistencia {
    /// La forma que corresponde a la modalidad: solo en una mixta la elige la persona; en las
    /// demás se ignora lo que indique.
    ///
    /// # Errors
    ///
    /// [`DominioError::DatoInvalido`] si la asamblea es mixta y no se eligió.
    pub fn resolver(modalidad: Modalidad, elegida: Option<Self>) -> Result<Self, DominioError> {
        match modalidad {
            Modalidad::Mixta => elegida.ok_or(DominioError::DatoInvalido {
                campo: "asistencia",
                regla: "elija si irá al salón o se conectará por videollamada",
            }),
            Modalidad::Virtual => Ok(Self::Videollamada),
            Modalidad::Presencial | Modalidad::Escrita => Ok(Self::Salon),
        }
    }
}

/// Largo máximo del nombre de quien autoriza.
pub const MAX_AUTORIZADO_POR: usize = 200;

/// Largo máximo del comentario de una autorización.
pub const MAX_COMENTARIO_AUTORIZACION: usize = 500;

/// Quién ordenó reabrir el registro o dejar entrar a un tardío.
///
/// Quien opera la mesa suele ser un tercero: ejecuta la orden, pero no la autoriza. Por eso el
/// nombre se escribe siempre y nunca se deduce de la cuenta que hace la operación.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutorizacionRegistro {
    autorizado_por: String,
    comentario: Option<String>,
}

impl AutorizacionRegistro {
    /// Valida y recorta los textos; un comentario en blanco equivale a no tenerlo.
    ///
    /// # Errors
    ///
    /// [`DominioError::DatoInvalido`] si falta quién autoriza o un texto supera su máximo.
    pub fn new(autorizado_por: &str, comentario: Option<&str>) -> Result<Self, DominioError> {
        let autorizado_por = autorizado_por.trim();
        if autorizado_por.is_empty() {
            return Err(DominioError::DatoInvalido {
                campo: "autorizado_por",
                regla: "indique quién autoriza",
            });
        }
        if autorizado_por.chars().count() > MAX_AUTORIZADO_POR {
            return Err(DominioError::DatoInvalido {
                campo: "autorizado_por",
                regla: "máximo 200 caracteres",
            });
        }
        let comentario = comentario.map(str::trim).filter(|c| !c.is_empty());
        if comentario.is_some_and(|c| c.chars().count() > MAX_COMENTARIO_AUTORIZACION) {
            return Err(DominioError::DatoInvalido {
                campo: "comentario",
                regla: "máximo 500 caracteres",
            });
        }
        Ok(Self {
            autorizado_por: autorizado_por.to_owned(),
            comentario: comentario.map(str::to_owned),
        })
    }

    /// Nombre (y cargo, si se escribió) de quien autoriza.
    pub fn autorizado_por(&self) -> &str {
        &self.autorizado_por
    }

    /// Observación libre de la mesa.
    pub fn comentario(&self) -> Option<&str> {
        self.comentario.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn ahora() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 20, 8, 0, 0).unwrap()
    }

    fn estado() -> EstadoCodigo {
        EstadoCodigo {
            codigo: "1025".into(),
            intentos_fallidos: 0,
            bloqueado_hasta: None,
        }
    }

    #[test]
    fn el_codigo_correcto_se_acepta_con_espacios_alrededor() {
        assert_eq!(
            estado().evaluar(" 1025 ", ahora()),
            ResultadoIntento::Correcto
        );
    }

    #[test]
    fn la_autorizacion_exige_quien_autoriza_y_recorta_los_textos() {
        let a = AutorizacionRegistro::new("  Ana Ruiz, presidenta ", Some("  ")).expect("válida");
        assert_eq!(a.autorizado_por(), "Ana Ruiz, presidenta");
        assert_eq!(a.comentario(), None);
        let con = AutorizacionRegistro::new("Ana", Some(" Llovía ")).expect("válida");
        assert_eq!(con.comentario(), Some("Llovía"));

        assert!(AutorizacionRegistro::new("   ", None).is_err());
        assert!(AutorizacionRegistro::new(&"a".repeat(201), None).is_err());
        assert!(AutorizacionRegistro::new("Ana", Some(&"ñ".repeat(500))).is_ok());
        assert!(AutorizacionRegistro::new("Ana", Some(&"ñ".repeat(501))).is_err());
    }

    #[test]
    fn un_codigo_distinto_suma_un_fallo_sin_bloquear() {
        assert_eq!(
            estado().evaluar("1026", ahora()),
            ResultadoIntento::Incorrecto {
                intentos_fallidos: 1,
                bloqueado_hasta: None
            }
        );
    }

    #[test]
    fn el_tercer_fallo_bloquea_quince_minutos_y_reinicia_la_cuenta() {
        let mut e = estado();
        e.intentos_fallidos = 2;
        assert_eq!(
            e.evaluar("0000", ahora()),
            ResultadoIntento::Incorrecto {
                intentos_fallidos: 0,
                bloqueado_hasta: Some(ahora() + Duration::minutes(15))
            }
        );
    }

    #[test]
    fn bloqueado_ni_el_codigo_correcto_sirve() {
        let mut e = estado();
        e.bloqueado_hasta = Some(ahora() + Duration::minutes(5));
        assert_eq!(
            e.evaluar("1025", ahora()),
            ResultadoIntento::Bloqueado {
                hasta: ahora() + Duration::minutes(5)
            }
        );
    }

    #[test]
    fn vencido_el_bloqueo_el_codigo_correcto_vuelve_a_servir_y_los_fallos_empiezan_de_cero() {
        let mut e = estado();
        e.bloqueado_hasta = Some(ahora() - Duration::minutes(1));
        e.intentos_fallidos = 2;
        assert_eq!(e.evaluar("1025", ahora()), ResultadoIntento::Correcto);
        assert_eq!(
            e.evaluar("9999", ahora()),
            ResultadoIntento::Incorrecto {
                intentos_fallidos: 1,
                bloqueado_hasta: None
            }
        );
    }

    #[test]
    fn el_largo_distinto_es_incorrecto() {
        assert!(matches!(
            estado().evaluar("102", ahora()),
            ResultadoIntento::Incorrecto { .. }
        ));
    }

    #[test]
    fn cuatro_digitos_hasta_nueve_mil_novecientos_noventa_y_nueve_bienes() {
        assert_eq!(digitos_codigo(552), 4);
        assert_eq!(digitos_codigo(9_999), 4);
        assert_eq!(digitos_codigo(10_000), 5);
    }

    #[test]
    fn solo_un_autorregistro_pendiente_se_resuelve() {
        use EstadoAutorregistro::{Aprobado, Pendiente, Rechazado};
        assert_eq!(Pendiente.transicionar(Aprobado), Ok(Aprobado));
        assert_eq!(Pendiente.transicionar(Rechazado), Ok(Rechazado));
        assert!(Aprobado.transicionar(Rechazado).is_err());
        assert!(Rechazado.transicionar(Aprobado).is_err());
        assert!(Pendiente.transicionar(Pendiente).is_err());
    }

    #[test]
    fn la_forma_de_asistir_solo_se_elige_en_una_mixta() {
        use FormaAsistencia::{Salon, Videollamada};
        assert_eq!(
            FormaAsistencia::resolver(Modalidad::Mixta, Some(Videollamada)),
            Ok(Videollamada)
        );
        assert!(FormaAsistencia::resolver(Modalidad::Mixta, None).is_err());
        assert_eq!(
            FormaAsistencia::resolver(Modalidad::Virtual, Some(Salon)),
            Ok(Videollamada)
        );
        assert_eq!(
            FormaAsistencia::resolver(Modalidad::Presencial, None),
            Ok(Salon)
        );
    }
}
