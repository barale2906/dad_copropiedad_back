//! Planilla del censo: **una fila por persona y bien privado**, sobre bienes que ya existen. Dice
//! si la persona es propietaria, si reside y si es la persona principal (encargada) del bien. Sin
//! IO; lo que depende de lo ya registrado lo verifica el caso de uso. A qué bien va cada fila se
//! decide con [`IndiceBienes`](super::destino::IndiceBienes).
//!
//! | Columna | Obligatoria | Ejemplo |
//! |---|---|---|
//! | `codigo` | sí, salvo que venga `numero` | `T3-506` (el registrado en el bien) |
//! | `agrupacion` | no (con `numero`) | `T3` |
//! | `numero` | sí, salvo que venga `codigo` | `506` |
//! | `nombre` | sí | `Ana Pérez` |
//! | `tipo_documento` | no | `CC` |
//! | `documento` | sí | `52123456` |
//! | `telefono` | no | `573001234567` |
//! | `correo` | no | `ana@correo.co` |
//! | `propietario` | `propietario` o `residente` en `si` | `si` |
//! | `porcentaje` | no (solo propietarios) | `50` |
//! | `residente` | `propietario` o `residente` en `si` | `no` |
//! | `calidad` | sí, si reside y no es propietario | `tenedor` (arrendatario) |
//! | `principal` | una sola persona por bien | `si` |
//!
//! Los mensajes de error nunca repiten el valor de la celda.

use super::{
    destino::DestinoFila,
    normalizar_encabezado,
    planilla::{self, Celdas, PlanillaLeida},
    porcentaje_desde_planilla,
};
use crate::{
    CalidadResidencia, DireccionCorreo, Documento, TipoDocumento, copropiedad::Telefono,
    titularidad::Porcentaje,
};

/// Caracteres máximos del nombre de una persona (igual que `personas.nombre`).
const LARGO_MAXIMO_NOMBRE: usize = 200;

/// Columnas de la planilla del censo, en el orden de la plantilla.
pub const COLUMNAS_CENSO: [&str; 13] = [
    "codigo",
    "agrupacion",
    "numero",
    "nombre",
    "tipo_documento",
    "documento",
    "telefono",
    "correo",
    "propietario",
    "porcentaje",
    "residente",
    "calidad",
    "principal",
];

/// Persona de un bien privado leída de una fila válida. Es propietaria, residente o ambas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilaCenso {
    /// Número de la fila en la planilla (la 1 son los encabezados).
    pub fila: u32,
    /// Bien privado al que se refiere la fila.
    pub destino: DestinoFila,
    pub nombre: String,
    pub tipo_documento: Option<TipoDocumento>,
    pub documento: Documento,
    pub telefono: Option<Telefono>,
    pub correo: Option<DireccionCorreo>,
    pub propietario: bool,
    /// Solo de propietarios; `None` = no se indicó.
    pub porcentaje: Option<Porcentaje>,
    /// Calidad en que reside; `None` = no reside.
    pub residencia: Option<CalidadResidencia>,
    /// Persona encargada del bien (una sola por bien).
    pub principal: bool,
}

/// Resultado de leer la planilla del censo.
pub type PlanillaCenso = PlanillaLeida<FilaCenso>;

/// Lee la planilla (la primera fila son los encabezados, sin importar mayúsculas ni tildes).
pub fn leer_planilla_censo(filas: &[Vec<String>]) -> PlanillaCenso {
    planilla::leer(
        filas,
        &COLUMNAS_CENSO,
        &[&["nombre"], &["documento"], &["propietario", "residente"]],
        leer_fila,
    )
}

fn leer_fila(c: &mut Celdas<'_>) -> Option<FilaCenso> {
    let destino = c.destino();
    let nombre = match c.celda("nombre") {
        Some(v) if v.chars().count() <= LARGO_MAXIMO_NOMBRE => Some(v.to_owned()),
        Some(_) => {
            c.error("nombre", "el nombre supera 200 caracteres");
            None
        }
        None => {
            c.error("nombre", "falta el nombre");
            None
        }
    };
    let tipo_documento = c.convertir("tipo_documento", "CC, CE, TI, RC, PA, PPT o NIT", |v| {
        TipoDocumento::try_from(v.to_uppercase().as_str()).ok()
    });
    if c.celda("documento").is_none() {
        c.error("documento", "falta el documento");
    }
    let documento = c.documento("documento");
    let telefono = c.convertir(
        "telefono",
        "de 8 a 15 dígitos con indicativo de país",
        |v| Telefono::new(v).ok(),
    );
    let correo = c.convertir("correo", "correo electrónico inválido", |v| {
        DireccionCorreo::new(v).ok()
    });
    let propietario = c.si_o_no("propietario");
    let residente = c.si_o_no("residente");
    let principal = c.si_o_no("principal");
    if !propietario
        && !residente
        && planilla::si_o_no(c.celda("propietario")).is_some()
        && planilla::si_o_no(c.celda("residente")).is_some()
    {
        c.error(
            "residente",
            "la persona debe ser propietaria, residente o ambas",
        );
    }
    let porcentaje = match c.celda("porcentaje") {
        Some(_) if !propietario => {
            c.error("porcentaje", "solo los propietarios tienen porcentaje");
            None
        }
        _ => c.convertir(
            "porcentaje",
            "entre 0 y 100 con máximo 4 decimales",
            porcentaje_desde_planilla,
        ),
    };
    let residencia = residencia(c, propietario, residente);
    Some(FilaCenso {
        fila: c.fila,
        destino,
        nombre: nombre?,
        tipo_documento,
        documento: documento?,
        telefono,
        correo,
        propietario,
        porcentaje,
        residencia,
        principal,
    })
}

/// Calidad en que reside la persona de la fila, coherente con `propietario` y `residente`.
fn residencia(c: &mut Celdas<'_>, propietario: bool, residente: bool) -> Option<CalidadResidencia> {
    let calidad = c.convertir(
        "calidad",
        "propietario_residente, tenedor, familiar, huesped_temporal o empleado_domestico",
        |v| {
            let v = normalizar_encabezado(v);
            let v = if v == "arrendatario" { "tenedor" } else { &v };
            CalidadResidencia::try_from(v).ok()
        },
    );
    match (residente, propietario, calidad) {
        (false, _, None) => None,
        (false, ..) => {
            c.error("calidad", "la calidad exige `residente = si`");
            None
        }
        (true, true, None | Some(CalidadResidencia::PropietarioResidente)) => {
            Some(CalidadResidencia::PropietarioResidente)
        }
        (true, true, Some(_)) => {
            c.error(
                "calidad",
                "un propietario que reside es propietario_residente",
            );
            None
        }
        (true, false, Some(CalidadResidencia::PropietarioResidente)) => {
            c.error(
                "propietario",
                "un propietario residente exige `propietario = si`",
            );
            None
        }
        (true, false, Some(calidad)) => Some(calidad),
        (true, false, None) => {
            if c.celda("calidad").is_none() {
                c.error(
                    "calidad",
                    "indique la calidad: tenedor, familiar, huesped_temporal o empleado_domestico",
                );
            }
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use rust_decimal::dec;

    use super::*;

    const ENCABEZADO: &[&str] = &[
        "Código",
        "nombre",
        "documento",
        "propietario",
        "porcentaje",
        "residente",
        "calidad",
        "principal",
    ];

    fn leer(filas: &[&[&str]]) -> PlanillaCenso {
        let todas: Vec<Vec<String>> = std::iter::once(ENCABEZADO)
            .chain(filas.iter().copied())
            .map(|f| f.iter().map(|c| (*c).to_owned()).collect())
            .collect();
        leer_planilla_censo(&todas)
    }

    #[test]
    fn distingue_propietarios_residentes_y_principal() {
        let p = leer(&[
            &["T1-101", "Ana", "111", "si", "50 %", "Sí", "", "x"],
            &["T1-101", "Luis", "222", "no", "", "si", "Arrendatario", ""],
            &["T1-101", "Eva", "333", "SI", "50", "no", "", "no"],
        ]);
        assert!(p.errores.is_empty(), "{:?}", p.errores);
        assert_eq!(p.total_filas, 3);
        let [ana, luis, eva] = &p.filas[..] else {
            panic!("tres filas");
        };
        assert_eq!(
            ana.residencia,
            Some(CalidadResidencia::PropietarioResidente)
        );
        assert!(ana.propietario && ana.principal);
        assert_eq!(ana.porcentaje.map(Porcentaje::valor), Some(dec!(50)));
        assert_eq!(luis.residencia, Some(CalidadResidencia::Tenedor));
        assert!(!luis.propietario && !luis.principal);
        assert_eq!(eva.residencia, None);
        assert!(eva.propietario);
    }

    #[test]
    fn exige_un_vinculo_y_una_calidad_coherente() {
        let p = leer(&[
            &["T1-101", "Sin vínculo", "111", "no", "", "no", "", ""],
            &["T1-101", "Sin calidad", "222", "no", "", "si", "", ""],
            &[
                "T1-101",
                "Falso dueño",
                "333",
                "no",
                "",
                "si",
                "propietario_residente",
                "",
            ],
            &[
                "T1-101",
                "Dueño arrendado",
                "444",
                "si",
                "",
                "si",
                "tenedor",
                "",
            ],
            &[
                "T1-101",
                "Porcentaje",
                "555",
                "no",
                "10",
                "si",
                "familiar",
                "",
            ],
            &["", "Sin bien", "666", "si", "", "no", "", "quizá"],
        ]);
        assert!(p.filas.is_empty());
        let columnas: Vec<(u32, &str)> = p
            .errores
            .iter()
            .filter_map(|e| Some((e.fila, e.columna.as_deref()?)))
            .collect();
        assert_eq!(
            columnas,
            [
                (2, "residente"),
                (3, "calidad"),
                (4, "propietario"),
                (5, "calidad"),
                (6, "porcentaje"),
                (7, "codigo"),
                (7, "principal"),
            ]
        );
        assert!(!p.errores.iter().any(|e| e.mensaje.contains("quizá")));
    }

    #[test]
    fn exige_las_columnas_minimas() {
        let p = leer_planilla_censo(&[vec!["codigo".to_owned(), "nombre".to_owned()]]);
        let mensajes: Vec<_> = p.errores.iter().map(|e| e.columna.as_deref()).collect();
        assert_eq!(mensajes, [Some("documento"), None]);
    }
}
