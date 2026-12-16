//! Adaptador de planillas: implementa [`LectorPlanillas`] para importaciones masivas y, en
//! [`GeneradorXlsx`], las plantillas XLSX que se descargan para llenar.
//!
//! - **CSV** (`csv`): separador `;` o `,` (el que más aparezca en la primera línea; Excel en
//!   español guarda con `;`), UTF-8 con o sin BOM, comillas estándar.
//! - **XLSX** (`calamine`, Rust puro): primera hoja del libro. Los números se convierten a texto
//!   con su representación más corta (`0.00523`, `506`), así el dominio los valida igual que si
//!   vinieran de un CSV. Las celdas con formato de fecha salen como `AAAA-MM-DD` y las de
//!   porcentaje como se ven (`0.1755%`), no como la fracción que Excel guarda por dentro.
//!
//! La lectura no hace IO: recibe los bytes ya validados por tipo (`TipoArchivo::validar_planilla`).
//! Los errores no repiten el contenido del archivo (puede tener datos personales).

mod plantilla;

pub use plantilla::GeneradorXlsx;

use std::io::Cursor;

use application::{AppError, AppResult, puertos::LectorPlanillas};
use calamine::{Data, ExcelDateTime, Reader, Xlsx};
use chrono::{Days, NaiveDate};
use domain::TipoArchivo;
use rust_decimal::Decimal;

/// Lector de CSV y XLSX.
#[derive(Debug, Clone, Copy, Default)]
pub struct LectorCsvXlsx;

fn ilegible() -> AppError {
    AppError::Validacion("no se pudo leer la planilla: guárdela como CSV o XLSX".into())
}

fn separador(texto: &str) -> u8 {
    let primera = texto.lines().next().unwrap_or_default();
    if primera.matches(';').count() >= primera.matches(',').count() && primera.contains(';') {
        b';'
    } else {
        b','
    }
}

fn leer_csv(contenido: &[u8]) -> AppResult<Vec<Vec<String>>> {
    let texto = std::str::from_utf8(contenido).map_err(|_| ilegible())?;
    let texto = texto.trim_start_matches('\u{feff}');
    csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(separador(texto))
        .from_reader(texto.as_bytes())
        .records()
        .map(|r| {
            r.map(|fila| fila.iter().map(str::to_owned).collect())
                .map_err(|_| ilegible())
        })
        .collect()
}

fn celda(d: &Data) -> String {
    match d {
        Data::Empty | Data::Error(_) => String::new(),
        Data::String(s) => s.clone(),
        Data::Int(i) => i.to_string(),
        Data::Float(f) => f.to_string(),
        Data::Bool(b) => b.to_string(),
        Data::DateTime(f) if f.is_datetime() => fecha_excel(f).unwrap_or_else(|| f.to_string()),
        otro => otro.to_string(),
    }
}

/// Fecha de una celda de Excel (sistema de 1900: el día 0 es el 30 de diciembre de 1899), sin la
/// hora.
fn fecha_excel(f: &ExcelDateTime) -> Option<String> {
    let serial = f.as_f64().floor();
    if !(0.0..=2_958_465.0).contains(&serial) {
        return None;
    }
    // El rango comprobado arriba cabe en u64 sin pérdida.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let dias = serial as u64;
    NaiveDate::from_ymd_opt(1899, 12, 30)?
        .checked_add_days(Days::new(dias))
        .map(|d| d.format("%Y-%m-%d").to_string())
}

/// Un formato de número multiplica por 100 si tiene un `%` que no sea texto literal (entre
/// comillas o tras `\`).
fn es_formato_porcentaje(formato: &str) -> bool {
    let (mut literal, mut escapado) = (false, false);
    for c in formato.chars() {
        match c {
            _ if escapado => escapado = false,
            '"' => literal = !literal,
            _ if literal => {}
            '\\' => escapado = true,
            '%' => return true,
            _ => {}
        }
    }
    false
}

/// Número de una celda con formato de porcentaje, escrito como se ve.
fn porcentaje_excel(d: &Data) -> Option<String> {
    let numero = match d {
        Data::Float(f) => f.to_string(),
        Data::Int(i) => i.to_string(),
        _ => return None,
    };
    let valor = numero
        .parse::<Decimal>()
        .ok()?
        .checked_mul(Decimal::ONE_HUNDRED)?;
    Some(format!("{}%", valor.normalize()))
}

fn leer_xlsx(contenido: &[u8]) -> AppResult<Vec<Vec<String>>> {
    let mut libro: Xlsx<_> =
        calamine::open_workbook_from_rs(Cursor::new(contenido)).map_err(|_| ilegible())?;
    let nombre = libro.sheet_names().first().cloned().ok_or_else(ilegible)?;
    let hoja = libro.worksheet_range(&nombre).map_err(|_| ilegible())?;
    let estilos = libro.worksheet_style(&nombre).map_err(|_| ilegible())?;
    let (primera_fila, primera_columna) = hoja.start().unwrap_or_default();
    Ok((primera_fila..)
        .zip(hoja.rows())
        .map(|(f, fila)| {
            (primera_columna..)
                .zip(fila)
                .map(|(c, d)| {
                    estilos
                        .get((f, c))
                        .and_then(|e| e.number_format.as_ref())
                        .filter(|n| es_formato_porcentaje(&n.format_code))
                        .and_then(|_| porcentaje_excel(d))
                        .unwrap_or_else(|| celda(d))
                })
                .collect()
        })
        .collect())
}

impl LectorPlanillas for LectorCsvXlsx {
    fn leer(&self, tipo: TipoArchivo, contenido: &[u8]) -> AppResult<Vec<Vec<String>>> {
        match tipo {
            TipoArchivo::Csv => leer_csv(contenido),
            TipoArchivo::Xlsx => leer_xlsx(contenido),
            _ => Err(ilegible()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_con_punto_y_coma_bom_y_comillas() {
        let texto = "\u{feff}numero;coeficiente;propietario\n506;0,5230 %;\"Pérez; Ana\"\n";
        let filas = LectorCsvXlsx
            .leer(TipoArchivo::Csv, texto.as_bytes())
            .expect("legible");
        assert_eq!(filas[0], ["numero", "coeficiente", "propietario"]);
        assert_eq!(filas[1], ["506", "0,5230 %", "Pérez; Ana"]);
    }

    #[test]
    fn csv_con_comas_y_filas_de_distinto_largo() {
        let filas = LectorCsvXlsx
            .leer(TipoArchivo::Csv, b"numero,tipo\n101\n102,casa,extra\n")
            .expect("legible");
        assert_eq!(filas.len(), 3);
        assert_eq!(filas[1], ["101"]);
    }

    #[test]
    fn xlsx_real_de_la_plantilla() {
        let contenido = include_bytes!("../tests/fixtures/bienes_privados.xlsx");
        let filas = LectorCsvXlsx
            .leer(TipoArchivo::Xlsx, contenido)
            .expect("legible");
        assert_eq!(filas[0][0], "agrupacion");
        assert_eq!(filas[1][1], "506");
        assert_eq!(filas[1][3], "0.523");
    }

    #[test]
    fn las_celdas_con_formato_de_porcentaje_salen_como_se_ven() {
        let contenido = include_bytes!("../tests/fixtures/formatos_porcentaje.xlsx");
        let filas = LectorCsvXlsx
            .leer(TipoArchivo::Xlsx, contenido)
            .expect("legible");
        assert_eq!(filas[1], ["0.1755%", "50%"]);
        assert_eq!(filas[2][0], "0.1766%");
        // Un «%» entre comillas es solo texto: el número ya es el porcentaje.
        assert_eq!(filas[3], ["0.1755", "50"]);
    }

    #[test]
    fn las_fechas_de_excel_salen_en_iso() {
        use calamine::ExcelDateTimeType;
        let f = ExcelDateTime::new(46054.0, ExcelDateTimeType::DateTime, false);
        assert_eq!(fecha_excel(&f).as_deref(), Some("2026-02-01"));
        let fuera = ExcelDateTime::new(-1.0, ExcelDateTimeType::DateTime, false);
        assert_eq!(fecha_excel(&fuera), None);
    }

    #[test]
    fn archivo_corrupto_es_error_de_validacion() {
        assert!(matches!(
            LectorCsvXlsx.leer(TipoArchivo::Xlsx, b"PK\x03\x04xl/ roto"),
            Err(AppError::Validacion(_))
        ));
        assert!(LectorCsvXlsx.leer(TipoArchivo::Pdf, b"%PDF").is_err());
    }
}
