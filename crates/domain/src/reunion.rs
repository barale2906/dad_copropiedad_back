//! Reunión de la asamblea general de propietarios (Ley 675 de 2001, arts. 37–49): ciclo de
//! vida, modalidad, configuración por asamblea y plazos legales de la convocatoria.

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};

use crate::{DominioError, calendario};

/// Ciclo de vida de una reunión.
///
/// ```text
/// Borrador ─convocar─▶ Convocada ─abrir registro─▶ EnRegistro ─instalar─▶ Instalada ⇄ Suspendida
///    │                    │                           │                       │           │
///    └────────────────────┴───────cancelar────────────┘                       └──cerrar───┴─▶ Cerrada
/// ```
///
/// Una consulta por escrito (art. 43) pasa de `Convocada` a `Cerrada` al vencer el plazo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EstadoReunion {
    /// En preparación: orden del día, documentos y configuración editables.
    Borrador,
    /// Convocatoria enviada; el padrón quedó fijado. Se aceptan prerregistros.
    Convocada,
    /// El día de la reunión: la mesa registra asistentes y el quórum corre en vivo.
    EnRegistro,
    /// Quórum verificado y sesión instalada: sus preguntas pueden abrirse.
    Instalada,
    /// Receso: no se abren preguntas; la asistencia sigue registrándose.
    Suspendida,
    Cerrada,
    Cancelada,
}

enum_texto!(EstadoReunion {
    Borrador => "borrador",
    Convocada => "convocada",
    EnRegistro => "en_registro",
    Instalada => "instalada",
    Suspendida => "suspendida",
    Cerrada => "cerrada",
    Cancelada => "cancelada",
});

impl EstadoReunion {
    /// Valida y aplica una transición. Única fuente de verdad de las transiciones.
    ///
    /// # Errors
    ///
    /// [`DominioError::TransicionInvalida`] si no está permitida.
    pub fn transicionar(self, hacia: Self) -> Result<Self, DominioError> {
        use EstadoReunion::{
            Borrador, Cancelada, Cerrada, Convocada, EnRegistro, Instalada, Suspendida,
        };
        match (self, hacia) {
            (Borrador, Convocada | Cancelada)
            | (Convocada, EnRegistro | Cancelada | Cerrada)
            | (EnRegistro, Instalada | Cancelada)
            | (Instalada, Suspendida | Cerrada)
            | (Suspendida, Instalada | Cerrada) => Ok(hacia),
            _ => Err(DominioError::TransicionInvalida {
                entidad: "reunión",
                desde: self.as_str(),
                hacia: hacia.as_str(),
            }),
        }
    }

    /// Una pregunta solo puede abrirse en una reunión instalada.
    ///
    /// # Errors
    ///
    /// [`DominioError::ReunionNoInstalada`].
    pub fn exigir_instalada(self) -> Result<(), DominioError> {
        if self == Self::Instalada {
            Ok(())
        } else {
            Err(DominioError::ReunionNoInstalada(self))
        }
    }

    /// ¿Se puede registrar asistencia (entrada, salida, poderes, rótulos)?
    pub const fn admite_registro(self) -> bool {
        matches!(self, Self::EnRegistro | Self::Instalada | Self::Suspendida)
    }

    /// ¿Se puede preparar (orden del día, documentos, configuración)?
    pub const fn editable(self) -> bool {
        matches!(self, Self::Borrador)
    }

    /// Reuniones con las que un asistente puede interactuar (registrarse o votar).
    pub const fn activa(self) -> bool {
        matches!(
            self,
            Self::Convocada | Self::EnRegistro | Self::Instalada | Self::Suspendida
        )
    }
}

/// Grupo de reuniones para hacerles seguimiento: las del momento, las que vienen y las que ya
/// terminaron.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrupoReunion {
    /// En registro, instalada o suspendida.
    EnCurso,
    /// En preparación o convocada.
    Proximas,
    /// Cerrada o cancelada.
    Pasadas,
}

enum_texto!(GrupoReunion {
    EnCurso => "en_curso",
    Proximas => "proximas",
    Pasadas => "pasadas",
});

/// Tipo de reunión según la Ley 675 (art. 39).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TipoReunion {
    /// Una vez al año, dentro de los tres meses siguientes al vencimiento del periodo
    /// presupuestal.
    Ordinaria,
    Extraordinaria,
}

enum_texto!(TipoReunion {
    Ordinaria => "ordinaria",
    Extraordinaria => "extraordinaria",
});

/// Cómo se reúne la asamblea.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Modalidad {
    Presencial,
    /// No presencial (art. 42): video en un proveedor externo; votación y quórum aquí.
    Virtual,
    /// Presencial y virtual a la vez: ambos suman al mismo quórum.
    Mixta,
    /// Decisión por comunicación escrita (art. 43): sin reunión, con plazo para responder.
    Escrita,
}

enum_texto!(Modalidad {
    Presencial => "presencial",
    Virtual => "virtual",
    Mixta => "mixta",
    Escrita => "escrita",
});

/// Qué pasa con los bienes privados del listado de morosos que entrega la copropiedad.
///
/// **Validar con asesor**: la jurisprudencia ha limitado restringir el voto del moroso; la
/// elección queda auditada y en el acta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EfectoMora {
    /// Solo se marca en el registro y en el acta.
    #[default]
    Informativo,
    /// Asiste y cuenta para el quórum, pero no vota.
    SinVoto,
    /// No vota ni cuenta para el quórum.
    SinVotoNiQuorum,
}

enum_texto!(EfectoMora {
    Informativo => "informativo",
    SinVoto => "sin_voto",
    SinVotoNiQuorum => "sin_voto_ni_quorum",
});

impl EfectoMora {
    /// Si un bien moroso vota con este efecto de la mora.
    pub const fn vota(self) -> bool {
        matches!(self, Self::Informativo)
    }

    /// Si un bien moroso cuenta para el quórum con este efecto de la mora.
    pub const fn cuenta_para_quorum(self) -> bool {
        !matches!(self, Self::SinVotoNiQuorum)
    }
}

/// Estado del acta de la reunión.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EstadoActa {
    Pendiente,
    /// PDF generado; puede regenerarse mientras no se apruebe.
    Generada,
    /// Aprobada por la comisión verificadora, con las firmas escaneadas.
    Aprobada,
    /// Publicada a los propietarios (libro de actas).
    Publicada,
}

enum_texto!(EstadoActa {
    Pendiente => "pendiente",
    Generada => "generada",
    Aprobada => "aprobada",
    Publicada => "publicada",
});

impl EstadoActa {
    /// # Errors
    ///
    /// [`DominioError::TransicionInvalida`] si no está permitida.
    pub fn transicionar(self, hacia: Self) -> Result<Self, DominioError> {
        use EstadoActa::{Aprobada, Generada, Pendiente, Publicada};
        match (self, hacia) {
            (Pendiente | Generada, Generada) | (Generada, Aprobada) | (Aprobada, Publicada) => {
                Ok(hacia)
            }
            _ => Err(DominioError::TransicionInvalida {
                entidad: "acta",
                desde: self.as_str(),
                hacia: hacia.as_str(),
            }),
        }
    }
}

/// Estado de un punto del orden del día.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EstadoPunto {
    Pendiente,
    EnCurso,
    Terminado,
    Aplazado,
}

enum_texto!(EstadoPunto {
    Pendiente => "pendiente",
    EnCurso => "en_curso",
    Terminado => "terminado",
    Aplazado => "aplazado",
});

impl EstadoPunto {
    /// # Errors
    ///
    /// [`DominioError::TransicionInvalida`] si no está permitida.
    pub fn transicionar(self, hacia: Self) -> Result<Self, DominioError> {
        use EstadoPunto::{Aplazado, EnCurso, Pendiente, Terminado};
        match (self, hacia) {
            (Pendiente | Aplazado, EnCurso)
            | (EnCurso, Terminado | Aplazado)
            | (Pendiente, Aplazado) => Ok(hacia),
            _ => Err(DominioError::TransicionInvalida {
                entidad: "punto del orden del día",
                desde: self.as_str(),
                hacia: hacia.as_str(),
            }),
        }
    }
}

/// Tipo de documento anexo a la convocatoria.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TipoDocumentoReunion {
    EstadosFinancieros,
    Presupuesto,
    Informe,
    Reglamento,
    Otro,
}

enum_texto!(TipoDocumentoReunion {
    EstadosFinancieros => "estados_financieros",
    Presupuesto => "presupuesto",
    Informe => "informe",
    Reglamento => "reglamento",
    Otro => "otro",
});

/// Cantidad máxima de videos en la lista de reproducción de la proyección de una asamblea: son
/// cortos y se repiten en bucle, más no aportan.
pub const MAX_VIDEOS_PROYECCION: usize = 5;

/// Valida la URL de un video de la proyección: `http` o `https`, con servidor, sin espacios, sin
/// usuario ni contraseña y de hasta 500 caracteres. Devuelve la URL tal cual (sin espacios en los
/// bordes).
///
/// # Errors
///
/// [`DominioError::DatoInvalido`] si no cumple.
pub fn validar_url_video(url: &str) -> Result<String, DominioError> {
    const CAMPO: &str = "url";
    let url = url.trim();
    let invalido = |regla| DominioError::DatoInvalido {
        campo: CAMPO,
        regla,
    };
    if url.chars().count() > 500 {
        return Err(invalido("admite hasta 500 caracteres"));
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(invalido("no puede llevar espacios"));
    }
    let resto = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or_else(|| invalido("debe empezar por http:// o https://"))?;
    let servidor = resto.split(['/', '?', '#']).next().unwrap_or_default();
    if servidor.is_empty() || servidor.contains('@') {
        return Err(invalido(
            "debe indicar el servidor, sin usuario ni contraseña",
        ));
    }
    Ok(url.to_owned())
}

/// Días calendario que la ley pide entre la convocatoria y una reunión ordinaria (art. 39).
/// Es **informativo**: el sistema no impide convocar con menos (la administración responde por
/// la convocatoria); queda en la auditoría cuántos días hubo.
pub const ANTELACION_ORDINARIA_DIAS: u64 = 15;
/// Plazo máximo para responder una consulta por escrito (art. 43: un mes).
pub const MESES_CONSULTA_ESCRITA: u32 = 1;
/// Hora de la segunda convocatoria y de la reunión por derecho propio (arts. 39 y 41).
pub const HORA_LEGAL: NaiveTime = match NaiveTime::from_hms_opt(20, 0, 0) {
    Some(h) => h,
    None => NaiveTime::MIN,
};

/// Antelación legal para convocar. `None` = la fija el reglamento (extraordinarias).
pub const fn antelacion_minima_dias(tipo: TipoReunion) -> Option<u64> {
    match tipo {
        TipoReunion::Ordinaria => Some(ANTELACION_ORDINARIA_DIAS),
        TipoReunion::Extraordinaria => None,
    }
}

/// Días calendario entre la convocatoria y la reunión (fechas locales); negativo si la fecha
/// de la reunión ya pasó.
pub fn dias_de_antelacion(convocada_el: NaiveDate, reunion_el: NaiveDate) -> i64 {
    (reunion_el - convocada_el).num_days()
}

/// ¿Los `dias` de antelación cumplen lo que pide la ley para ese tipo de reunión?
pub fn cumple_antelacion_legal(tipo: TipoReunion, dias: i64) -> bool {
    antelacion_minima_dias(tipo).is_none_or(|minimo| u64::try_from(dias).is_ok_and(|d| d >= minimo))
}

/// Fecha y hora local de la reunión de segunda convocatoria cuando la de primera no tuvo
/// quórum: el tercer día hábil siguiente, a las 8:00 p. m. (art. 41).
pub fn fecha_segunda_convocatoria(primera_el: NaiveDate) -> Option<NaiveDateTime> {
    calendario::sumar_dias_habiles(primera_el, 3).map(|d| d.and_time(HORA_LEGAL))
}

/// Fecha y hora local de la reunión ordinaria por derecho propio si no se convocó: el primer
/// día hábil del cuarto mes siguiente al vencimiento del periodo presupuestal, a las 8:00 p. m.
/// (art. 39, parágrafo). `fin_periodo` es el último día del periodo (normalmente el 31 de
/// diciembre).
pub fn fecha_derecho_propio(fin_periodo: NaiveDate) -> Option<NaiveDateTime> {
    let primero_siguiente = fin_periodo.succ_opt()?.with_day(1)?;
    let mut dia = primero_siguiente.checked_add_months(chrono::Months::new(3))?;
    while !calendario::es_dia_habil(dia) {
        dia = dia.succ_opt()?;
    }
    Some(dia.and_time(HORA_LEGAL))
}

/// Punto del orden del día que se carga solo al crear una asamblea ordinaria.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PuntoEstandar {
    /// Título del punto.
    pub titulo: String,
    /// Aclaración que acompaña al punto, si la tiene.
    pub descripcion: Option<String>,
}

/// Orden del día habitual de una asamblea ordinaria (art. 39 de la Ley 675).
///
/// Los puntos que nombran un año lo toman de `anio_asamblea` (el de la fecha de la reunión):
/// los estados financieros son los del cierre del año anterior y el presupuesto, el del año de
/// la asamblea. Es solo el punto de partida: la administración puede editarlo mientras la
/// reunión esté en borrador.
pub fn orden_del_dia_ordinaria(anio_asamblea: i32) -> Vec<PuntoEstandar> {
    let punto = |titulo: String, descripcion: Option<&str>| PuntoEstandar {
        titulo,
        descripcion: descripcion.map(str::to_owned),
    };
    vec![
        punto(
            "Instalación de Asamblea y Registro de Propietarios".into(),
            None,
        ),
        punto("Verificación del quórum".into(), None),
        punto(
            "Postulación y designación del presidente y secretario de la Asamblea".into(),
            None,
        ),
        punto("Lectura y aprobación del orden del día".into(), None),
        punto(
            "Lectura y aprobación del reglamento de la asamblea".into(),
            None,
        ),
        punto("Dictamen del Revisor Fiscal".into(), None),
        punto(
            "Nombramiento de la comisión verificadora del acta de la presente Asamblea".into(),
            None,
        ),
        punto(
            "Informe de la Administración y del Consejo de Administración".into(),
            None,
        ),
        punto(
            format!(
                "Presentación, análisis y aprobación de los estados financieros al 31 de diciembre de {}",
                anio_asamblea - 1
            ),
            None,
        ),
        punto(
            format!("Presentación y aprobación del presupuesto del año {anio_asamblea}"),
            None,
        ),
        punto(
            "Postulación, nombramiento y elección del Consejo de Administración".into(),
            None,
        ),
        punto(
            "Postulación, nombramiento y elección del Comité de Convivencia".into(),
            None,
        ),
        punto(
            "Postulación, nombramiento y elección del Revisor Fiscal".into(),
            None,
        ),
        punto(
            "Proposiciones y varios".into(),
            Some(
                "Los copropietarios que tengan propuestas para incluir deben pasarlas por escrito a la Administración dentro del plazo que fije la convocatoria.",
            ),
        ),
        punto("Verificación del quórum".into(), None),
    ]
}

/// Pregunta de votación que se carga sola al crear una asamblea ordinaria.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreguntaEstandar {
    /// Enunciado de la pregunta sí/no.
    pub enunciado: String,
    /// Posición (desde 0) en [`orden_del_dia_ordinaria`] del punto que la motiva.
    pub indice_punto: usize,
}

/// Preguntas habituales de una asamblea ordinaria: aprobar el orden del día, los estados
/// financieros del año anterior y el presupuesto del año de la asamblea. Cada una queda ligada
/// al punto del orden del día que la motiva ([`orden_del_dia_ordinaria`]). Como el orden del
/// día, es solo un punto de partida: se edita, reordena y borra mientras estén en borrador.
pub fn preguntas_ordinaria(anio_asamblea: i32) -> Vec<PreguntaEstandar> {
    vec![
        PreguntaEstandar {
            enunciado: "¿Aprueba el orden del día?".into(),
            indice_punto: 3,
        },
        PreguntaEstandar {
            enunciado: format!(
                "¿Aprueba los estados financieros del período {}?",
                anio_asamblea - 1
            ),
            indice_punto: 8,
        },
        PreguntaEstandar {
            enunciado: format!("¿Aprueba el presupuesto para el año {anio_asamblea}?"),
            indice_punto: 9,
        },
    ]
}

/// Nuevo orden de los elementos que se pueden mover (puntos del orden del día o preguntas).
///
/// `actual` trae cada elemento movible con su posición de hoy; `pedido` es la misma lista de
/// ids en el orden que se quiere. Los elementos ocupan las posiciones que hoy tienen **entre
/// sí**: lo que no se mueve (un punto ya tratado, una pregunta ya abierta) conserva la suya.
/// Devuelve solo los que cambian de posición.
///
/// # Errors
///
/// [`DominioError::DatoInvalido`] si `pedido` repite un id, o no es exactamente el conjunto de
/// `actual`.
pub fn reordenar<T: Copy + Eq>(
    actual: &[(T, u16)],
    pedido: &[T],
) -> Result<Vec<(T, u16)>, DominioError> {
    let invalido = || DominioError::DatoInvalido {
        campo: "orden",
        regla: "debe traer cada elemento que se puede mover, una sola vez",
    };
    if pedido.len() != actual.len()
        || pedido
            .iter()
            .enumerate()
            .any(|(i, id)| pedido[..i].contains(id) || !actual.iter().any(|(a, _)| a == id))
    {
        return Err(invalido());
    }
    let mut posiciones: Vec<u16> = actual.iter().map(|(_, o)| *o).collect();
    posiciones.sort_unstable();
    Ok(pedido
        .iter()
        .zip(posiciones)
        .filter(|(id, posicion)| actual.iter().any(|(a, o)| a == *id && o != posicion))
        .map(|(id, posicion)| (*id, posicion))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::EstadoReunion::*;
    use super::*;

    fn fecha(a: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(a, m, d).unwrap()
    }

    #[test]
    fn transiciones_validas_e_invalidas() {
        for (d, h) in [
            (Borrador, Convocada),
            (Convocada, EnRegistro),
            (EnRegistro, Instalada),
            (Instalada, Suspendida),
            (Suspendida, Instalada),
            (Instalada, Cerrada),
            (Convocada, Cerrada),
            (EnRegistro, Cancelada),
        ] {
            assert_eq!(d.transicionar(h).unwrap(), h, "{d} -> {h}");
        }
        for (d, h) in [
            (Borrador, Instalada),
            (Convocada, Instalada),
            (Cerrada, Instalada),
            (Instalada, Cancelada),
            (Cancelada, Convocada),
            (Instalada, EnRegistro),
        ] {
            assert!(d.transicionar(h).is_err(), "{d} -> {h}");
        }
    }

    #[test]
    fn solo_instalada_permite_abrir_preguntas() {
        assert!(Instalada.exigir_instalada().is_ok());
        for e in [Convocada, EnRegistro, Suspendida] {
            assert!(e.exigir_instalada().is_err());
        }
    }

    #[test]
    fn registro_y_edicion_segun_estado() {
        assert!(EnRegistro.admite_registro() && Suspendida.admite_registro());
        assert!(!Convocada.admite_registro() && !Cerrada.admite_registro());
        assert!(Borrador.editable() && !Convocada.editable());
    }

    #[test]
    fn textos_ida_y_vuelta() {
        for e in EstadoReunion::TODOS {
            assert_eq!(EstadoReunion::try_from(e.as_str()).unwrap(), *e);
        }
        for m in Modalidad::TODOS {
            assert_eq!(Modalidad::try_from(m.as_str()).unwrap(), *m);
        }
        for e in EfectoMora::TODOS {
            assert_eq!(EfectoMora::try_from(e.as_str()).unwrap(), *e);
        }
    }

    #[test]
    fn efecto_de_la_mora() {
        assert!(EfectoMora::Informativo.vota() && EfectoMora::Informativo.cuenta_para_quorum());
        assert!(!EfectoMora::SinVoto.vota() && EfectoMora::SinVoto.cuenta_para_quorum());
        assert!(!EfectoMora::SinVotoNiQuorum.cuenta_para_quorum());
    }

    #[test]
    fn la_antelacion_se_mide_y_solo_la_ordinaria_tiene_minimo_legal() {
        let convocada = fecha(2027, 3, 1);
        assert_eq!(dias_de_antelacion(convocada, fecha(2027, 3, 16)), 15);
        assert_eq!(dias_de_antelacion(convocada, convocada), 0);
        assert_eq!(dias_de_antelacion(convocada, fecha(2027, 2, 28)), -1);
        assert!(cumple_antelacion_legal(TipoReunion::Ordinaria, 15));
        assert!(!cumple_antelacion_legal(TipoReunion::Ordinaria, 14));
        assert!(cumple_antelacion_legal(TipoReunion::Extraordinaria, 0));
    }

    #[test]
    fn segunda_convocatoria_tercer_dia_habil_a_las_ocho() {
        // Jueves Santo de 2026: no cuentan Viernes Santo ni el fin de semana.
        assert_eq!(
            fecha_segunda_convocatoria(fecha(2026, 4, 2)),
            Some(fecha(2026, 4, 8).and_time(HORA_LEGAL))
        );
    }

    #[test]
    fn derecho_propio_primer_dia_habil_de_abril() {
        assert_eq!(
            fecha_derecho_propio(fecha(2026, 12, 31)),
            Some(fecha(2027, 4, 1).and_time(HORA_LEGAL))
        );
        // Periodo 2028: el 1 de abril de 2029 es domingo de Pascua; el lunes 2 es hábil.
        assert_eq!(
            fecha_derecho_propio(fecha(2028, 12, 31)),
            Some(fecha(2029, 4, 2).and_time(HORA_LEGAL))
        );
    }

    #[test]
    fn reordenar_usa_las_posiciones_que_ya_ocupan_los_elementos_movibles() {
        // 2 y 4 ya se trataron y no se mueven: los pendientes se reparten 1, 3 y 5.
        let actual = [(10, 1), (30, 3), (50, 5)];
        assert_eq!(
            reordenar(&actual, &[50, 10, 30]).unwrap(),
            vec![(50, 1), (10, 3), (30, 5)]
        );
        // Sin cambios no devuelve nada.
        assert!(reordenar(&actual, &[10, 30, 50]).unwrap().is_empty());
    }

    #[test]
    fn reordenar_rechaza_repetidos_faltantes_y_ajenos() {
        let actual = [(1, 1), (2, 2), (3, 3)];
        for pedido in [
            &[1, 1, 2][..],
            &[1, 2][..],
            &[1, 2, 3, 4][..],
            &[1, 2, 9][..],
        ] {
            assert!(reordenar(&actual, pedido).is_err(), "{pedido:?}");
        }
    }

    #[test]
    fn las_preguntas_de_la_ordinaria_apuntan_al_punto_que_las_motiva() {
        let puntos = orden_del_dia_ordinaria(2027);
        let preguntas = preguntas_ordinaria(2027);
        assert_eq!(preguntas.len(), 3);
        assert_eq!(preguntas[0].enunciado, "¿Aprueba el orden del día?");
        assert_eq!(
            preguntas[1].enunciado,
            "¿Aprueba los estados financieros del período 2026?"
        );
        assert_eq!(
            preguntas[2].enunciado,
            "¿Aprueba el presupuesto para el año 2027?"
        );
        let titulos: Vec<&str> = preguntas
            .iter()
            .map(|q| puntos[q.indice_punto].titulo.as_str())
            .collect();
        assert!(titulos[0].contains("orden del día"));
        assert!(titulos[1].contains("estados financieros"));
        assert!(titulos[2].contains("presupuesto"));
    }

    #[test]
    fn acta_y_puntos() {
        assert!(
            EstadoActa::Pendiente
                .transicionar(EstadoActa::Generada)
                .is_ok()
        );
        assert!(
            EstadoActa::Generada
                .transicionar(EstadoActa::Generada)
                .is_ok()
        );
        assert!(
            EstadoActa::Pendiente
                .transicionar(EstadoActa::Aprobada)
                .is_err()
        );
        assert!(
            EstadoActa::Publicada
                .transicionar(EstadoActa::Generada)
                .is_err()
        );
        assert!(
            EstadoPunto::Pendiente
                .transicionar(EstadoPunto::EnCurso)
                .is_ok()
        );
        assert!(
            EstadoPunto::Terminado
                .transicionar(EstadoPunto::EnCurso)
                .is_err()
        );
    }

    #[test]
    fn la_url_de_un_video_exige_http_servidor_y_nada_de_credenciales() {
        assert_eq!(
            validar_url_video("  https://medios.ph.co/bienvenida.mp4 "),
            Ok("https://medios.ph.co/bienvenida.mp4".to_owned())
        );
        assert!(validar_url_video("http://192.168.1.10:8080/v.webm?x=1").is_ok());
        for mala in [
            "ftp://x.co/v.mp4",
            "javascript:alert(1)",
            "https://",
            "https:///v.mp4",
            "https://usuario:clave@x.co/v.mp4",
            "https://x.co/un video.mp4",
            "//x.co/v.mp4",
            "",
        ] {
            assert!(validar_url_video(mala).is_err(), "{mala}");
        }
        let larga = format!("https://x.co/{}", "a".repeat(500));
        assert!(validar_url_video(&larga).is_err());
    }

    #[test]
    fn orden_del_dia_ordinaria_toma_los_anios_de_la_fecha_de_la_asamblea() {
        let puntos = orden_del_dia_ordinaria(2026);
        assert_eq!(puntos.len(), 15);
        assert_eq!(
            puntos[0].titulo,
            "Instalación de Asamblea y Registro de Propietarios"
        );
        assert!(puntos[8].titulo.ends_with("al 31 de diciembre de 2025"));
        assert!(puntos[9].titulo.ends_with("presupuesto del año 2026"));
        assert!(puntos[13].descripcion.is_some());
        assert!(puntos.iter().all(|p| p.titulo.chars().count() <= 300));
        assert!(
            puntos
                .iter()
                .filter_map(|p| p.descripcion.as_ref())
                .all(|d| d.chars().count() <= 4000)
        );
    }
}
