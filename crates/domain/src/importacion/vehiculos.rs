//! Planilla de vehículos: **una fila por vehículo** de un bien privado que ya existe. Sin IO; lo
//! que depende de lo ya registrado lo verifica el caso de uso.
//!
//! | Columna | Obligatoria | Ejemplo |
//! |---|---|---|
//! | `codigo` | sí, salvo que venga `numero` | `T3-506` (el registrado en el bien) |
//! | `agrupacion` | no (con `numero`) | `T3` |
//! | `numero` | sí, salvo que venga `codigo` | `506` |
//! | `tipo` | sí | `carro`, `moto`, `bicicleta` u `otro` |
//! | `placa` | carros y motos | `ABC123` |
//! | `marca` | no | `Mazda` |
//! | `color` | no | `Rojo` |
//! | `documento_responsable` | no | `52123456` (propietario o residente del bien) |
//!
//! Los mensajes de error nunca repiten el valor de la celda.

use super::{
    destino::DestinoFila,
    normalizar_encabezado,
    planilla::{self, Celdas, PlanillaLeida},
};
use crate::{Documento, Placa, TipoVehiculo, copropiedad::texto_opcional};

/// Columnas de la planilla de vehículos, en el orden de la plantilla.
pub const COLUMNAS_VEHICULOS: [&str; 8] = [
    "codigo",
    "agrupacion",
    "numero",
    "tipo",
    "placa",
    "marca",
    "color",
    "documento_responsable",
];

/// Vehículo leído de una fila válida.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilaVehiculo {
    /// Número de la fila en la planilla (la 1 son los encabezados).
    pub fila: u32,
    pub destino: DestinoFila,
    pub tipo: TipoVehiculo,
    pub placa: Option<Placa>,
    pub marca: Option<String>,
    pub color: Option<String>,
    pub documento_responsable: Option<Documento>,
}

/// Lee la planilla (la primera fila son los encabezados, sin importar mayúsculas ni tildes).
pub fn leer_planilla_vehiculos(filas: &[Vec<String>]) -> PlanillaLeida<FilaVehiculo> {
    planilla::leer(filas, &COLUMNAS_VEHICULOS, &[&["tipo"]], leer_fila)
}

fn texto(c: &mut Celdas<'_>, columna: &'static str, maximo: usize) -> Option<String> {
    c.convertir(columna, "texto demasiado largo", |v| {
        texto_opcional(columna, Some(v), maximo).ok().flatten()
    })
}

fn leer_fila(c: &mut Celdas<'_>) -> Option<FilaVehiculo> {
    let destino = c.destino();
    if c.celda("tipo").is_none() {
        c.error("tipo", "falta el tipo: carro, moto, bicicleta u otro");
    }
    let tipo = c.convertir("tipo", "carro, moto, bicicleta u otro", |v| {
        TipoVehiculo::try_from(normalizar_encabezado(v).as_str()).ok()
    });
    let placa = c.convertir("placa", "de 4 a 8 letras o dígitos, p. ej. ABC123", |v| {
        Placa::new(v).ok()
    });
    if c.celda("placa").is_none() && tipo.is_some_and(TipoVehiculo::exige_placa) {
        c.error("placa", "los carros y las motos deben tener placa");
    }
    let marca = texto(c, "marca", 60);
    let color = texto(c, "color", 40);
    let documento_responsable = c.documento("documento_responsable");
    Some(FilaVehiculo {
        fila: c.fila,
        destino,
        tipo: tipo?,
        placa,
        marca,
        color,
        documento_responsable,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carros_y_motos_exigen_placa_y_la_bicicleta_no() {
        let filas: Vec<Vec<String>> = [
            ["codigo", "tipo", "placa"],
            ["T1-101", "Carro", "abc-123"],
            ["T1-101", "bicicleta", ""],
            ["T1-101", "moto", ""],
        ]
        .iter()
        .map(|f| f.iter().map(|c| (*c).to_owned()).collect())
        .collect();
        let p = leer_planilla_vehiculos(&filas);
        assert_eq!(p.filas.len(), 2);
        assert_eq!(p.filas[0].placa.as_ref().map(Placa::as_str), Some("ABC123"));
        let columnas: Vec<(u32, Option<&str>)> = p
            .errores
            .iter()
            .map(|e| (e.fila, e.columna.as_deref()))
            .collect();
        assert_eq!(columnas, [(4, Some("placa"))]);
    }
}
