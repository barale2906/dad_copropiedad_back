//! Planilla de mascotas: **una fila por mascota** de un bien privado que ya existe. Sin IO; lo
//! que depende de lo ya registrado lo verifica el caso de uso.
//!
//! | Columna | Obligatoria | Ejemplo |
//! |---|---|---|
//! | `codigo` | sí, salvo que venga `numero` | `T3-506` (el registrado en el bien) |
//! | `agrupacion` | no (con `numero`) | `T3` |
//! | `numero` | sí, salvo que venga `codigo` | `506` |
//! | `especie` | sí | `perro`, `gato` u `otro` |
//! | `nombre` | sí | `Toby` |
//! | `raza` | no | `Criollo` |
//! | `potencialmente_peligrosa` | no (`no`) | `si` |
//! | `vacunas_vencen` | no | `2027-03-15` o `15/03/2027` |
//! | `poliza_numero` | no | `PZ-8841` |
//! | `poliza_vence` | no | `2027-06-30` |
//! | `esterilizada` | no (`no`) | `si` |
//! | `documento_responsable` | no | `52123456` (propietario o residente del bien) |
//!
//! Los mensajes de error nunca repiten el valor de la celda.

use chrono::NaiveDate;

use super::{
    destino::DestinoFila,
    empleados::fecha,
    normalizar_encabezado,
    planilla::{self, Celdas, PlanillaLeida},
};
use crate::{Documento, EspecieMascota, copropiedad::texto_opcional};

/// Columnas de la planilla de mascotas, en el orden de la plantilla.
pub const COLUMNAS_MASCOTAS: [&str; 12] = [
    "codigo",
    "agrupacion",
    "numero",
    "especie",
    "nombre",
    "raza",
    "potencialmente_peligrosa",
    "vacunas_vencen",
    "poliza_numero",
    "poliza_vence",
    "esterilizada",
    "documento_responsable",
];

/// Mascota leída de una fila válida.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilaMascota {
    /// Número de la fila en la planilla (la 1 son los encabezados).
    pub fila: u32,
    pub destino: DestinoFila,
    pub especie: EspecieMascota,
    pub nombre: String,
    pub raza: Option<String>,
    pub potencialmente_peligrosa: bool,
    pub vacunas_vencen: Option<NaiveDate>,
    pub poliza_numero: Option<String>,
    pub poliza_vence: Option<NaiveDate>,
    pub esterilizada: bool,
    pub documento_responsable: Option<Documento>,
}

/// Lee la planilla (la primera fila son los encabezados, sin importar mayúsculas ni tildes).
pub fn leer_planilla_mascotas(filas: &[Vec<String>]) -> PlanillaLeida<FilaMascota> {
    planilla::leer(
        filas,
        &COLUMNAS_MASCOTAS,
        &[&["especie"], &["nombre"]],
        leer_fila,
    )
}

/// Texto opcional de máximo 60 caracteres.
fn texto(c: &mut Celdas<'_>, columna: &'static str) -> Option<String> {
    c.convertir(columna, "máximo 60 caracteres", |v| {
        texto_opcional(columna, Some(v), 60).ok().flatten()
    })
}

fn leer_fila(c: &mut Celdas<'_>) -> Option<FilaMascota> {
    let destino = c.destino();
    if c.celda("especie").is_none() {
        c.error("especie", "falta la especie: perro, gato u otro");
    }
    let especie = c.convertir("especie", "perro, gato u otro", |v| {
        EspecieMascota::try_from(normalizar_encabezado(v).as_str()).ok()
    });
    if c.celda("nombre").is_none() {
        c.error("nombre", "falta el nombre de la mascota");
    }
    let nombre = texto(c, "nombre");
    let raza = texto(c, "raza");
    let poliza_numero = texto(c, "poliza_numero");
    let potencialmente_peligrosa = c.si_o_no("potencialmente_peligrosa");
    let esterilizada = c.si_o_no("esterilizada");
    let vacunas_vencen = c.convertir("vacunas_vencen", "fecha como AAAA-MM-DD", fecha);
    let poliza_vence = c.convertir("poliza_vence", "fecha como AAAA-MM-DD", fecha);
    let documento_responsable = c.documento("documento_responsable");
    Some(FilaMascota {
        fila: c.fila,
        destino,
        especie: especie?,
        nombre: nombre?,
        raza,
        potencialmente_peligrosa,
        vacunas_vencen,
        poliza_numero,
        poliza_vence,
        esterilizada,
        documento_responsable,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leer(filas: &[&[&str]]) -> PlanillaLeida<FilaMascota> {
        let todas: Vec<Vec<String>> =
            std::iter::once(&["codigo", "especie", "nombre", "vacunas_vencen"][..])
                .chain(filas.iter().copied())
                .map(|f| f.iter().map(|c| (*c).to_owned()).collect())
                .collect();
        leer_planilla_mascotas(&todas)
    }

    #[test]
    fn lee_la_especie_y_las_fechas() {
        let p = leer(&[&["T1-101", "Perro", "Toby", "15/03/2027"]]);
        assert!(p.errores.is_empty(), "{:?}", p.errores);
        assert_eq!(p.filas[0].especie, EspecieMascota::Perro);
        assert_eq!(
            p.filas[0].vacunas_vencen,
            NaiveDate::from_ymd_opt(2027, 3, 15)
        );
    }

    #[test]
    fn exige_especie_nombre_y_bien() {
        let p = leer(&[
            &["T1-101", "hámster", "", "mañana"],
            &["", "gato", "Mía", ""],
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
                (2, "especie"),
                (2, "nombre"),
                (2, "vacunas_vencen"),
                (3, "codigo"),
            ]
        );
    }
}
