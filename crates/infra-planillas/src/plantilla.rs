//! Plantillas XLSX con `rust_xlsxwriter`: la hoja para llenar (la primera, que es la que lee la
//! importación), la hoja de códigos y la de instrucciones.

use application::{
    AppError, AppResult,
    puertos::{
        GeneradorPlanillas,
        planillas::{BienAyuda, ColumnaPlantilla, LibroPlantilla, TipoColumna},
    },
};
use rust_xlsxwriter::{
    DataValidation, DataValidationErrorStyle, Format, Formula, Workbook, Worksheet, XlsxError,
};

/// Nombre de la hoja con los bienes privados.
const HOJA_CODIGOS: &str = "Códigos";

/// Generador de plantillas XLSX.
#[derive(Debug, Clone, Copy, Default)]
pub struct GeneradorXlsx;

fn no_generado(e: XlsxError) -> AppError {
    AppError::Infraestructura(Box::new(e))
}

fn encabezados(hoja: &mut Worksheet, nombres: &[&str]) -> Result<(), XlsxError> {
    let negrita = Format::new().set_bold();
    for (columna, nombre) in (0u16..).zip(nombres) {
        hoja.write_string_with_format(0, columna, *nombre, &negrita)?;
    }
    hoja.set_freeze_panes(1, 0)?;
    Ok(())
}

/// Lista desplegable que no admite otros valores.
fn lista(validacion: DataValidation) -> Result<DataValidation, XlsxError> {
    validacion
        .set_error_style(DataValidationErrorStyle::Stop)
        .set_error_title("Valor no válido")?
        .set_error_message("Elija un valor de la lista.")
}

/// Columna del código en la hoja para llenar, para las fórmulas que dependen de él.
fn letra_del_codigo(columnas: &[ColumnaPlantilla]) -> Option<char> {
    let posicion = columnas
        .iter()
        .position(|c| c.tipo == TipoColumna::CodigoBien)?;
    "ABCDEFGHIJKLMNOPQRSTUVWXYZ".chars().nth(posicion)
}

fn hoja_para_llenar(hoja: &mut Worksheet, libro: &LibroPlantilla) -> Result<(), XlsxError> {
    hoja.set_name(libro.hoja)?;
    let nombres: Vec<&str> = libro.columnas.iter().map(|c| c.nombre).collect();
    encabezados(hoja, &nombres)?;
    // Las fórmulas sin código deben verse (y leerse) vacías, no como 0.
    hoja.set_formula_result_default("");
    let ultima = libro.filas.max(1);
    let ultimo_bien = libro.bienes.len().max(1) + 1;
    let codigo = letra_del_codigo(&libro.columnas);
    for (columna, c) in (0u16..).zip(&libro.columnas) {
        hoja.set_column_width(columna, 18)?;
        match &c.tipo {
            TipoColumna::CodigoBien => {
                hoja.set_column_format(columna, &Format::new().set_num_format("@"))?;
                if !libro.bienes.is_empty() {
                    let origen = Formula::new(format!("='{HOJA_CODIGOS}'!$A$2:$A${ultimo_bien}"));
                    let validacion = lista(DataValidation::new().allow_list_formula(origen))?;
                    hoja.add_data_validation(1, columna, ultima, columna, &validacion)?;
                }
            }
            TipoColumna::AgrupacionDelBien | TipoColumna::NumeroDelBien => {
                let Some(letra) = codigo else {
                    continue;
                };
                let indice = if c.tipo == TipoColumna::AgrupacionDelBien {
                    2
                } else {
                    3
                };
                for fila in 1..=ultima {
                    let f = fila + 1;
                    // `&""`: una celda vacía de la hoja de códigos sale vacía y no como 0.
                    hoja.write_formula(
                        fila,
                        columna,
                        Formula::new(format!(
                            "=IF(${letra}{f}=\"\",\"\",IFERROR(VLOOKUP(${letra}{f},\
                             '{HOJA_CODIGOS}'!$A$2:$C${ultimo_bien},{indice},FALSE)&\"\",\"\"))"
                        )),
                    )?;
                }
            }
            TipoColumna::Opciones(opciones) => {
                let validacion = lista(DataValidation::new().allow_list_strings(opciones)?)?;
                hoja.add_data_validation(1, columna, ultima, columna, &validacion)?;
            }
            TipoColumna::Texto => {
                hoja.set_column_format(columna, &Format::new().set_num_format("@"))?;
            }
            TipoColumna::Fecha => {
                hoja.set_column_format(columna, &Format::new().set_num_format("yyyy-mm-dd"))?;
            }
            TipoColumna::Libre => {}
        }
    }
    Ok(())
}

fn hoja_de_codigos(hoja: &mut Worksheet, bienes: &[BienAyuda]) -> Result<(), XlsxError> {
    hoja.set_name(HOJA_CODIGOS)?;
    encabezados(hoja, &["codigo", "agrupacion", "numero", "tipo"])?;
    for (fila, b) in (1u32..).zip(bienes) {
        hoja.write_string(fila, 0, &b.codigo)?;
        hoja.write_string(fila, 1, b.agrupacion.as_deref().unwrap_or_default())?;
        hoja.write_string(fila, 2, b.numero.as_deref().unwrap_or_default())?;
        hoja.write_string(fila, 3, b.tipo)?;
    }
    hoja.set_column_width(0, 24)?;
    Ok(())
}

fn hoja_de_instrucciones(
    hoja: &mut Worksheet,
    columnas: &[ColumnaPlantilla],
) -> Result<(), XlsxError> {
    hoja.set_name("Instrucciones")?;
    encabezados(hoja, &["columna", "qué escribir"])?;
    for (fila, c) in (1u32..).zip(columnas) {
        hoja.write_string(fila, 0, c.nombre)?;
        hoja.write_string(fila, 1, c.ayuda)?;
    }
    hoja.set_column_width(0, 26)?;
    hoja.set_column_width(1, 90)?;
    Ok(())
}

fn armar(libro: &LibroPlantilla) -> Result<Vec<u8>, XlsxError> {
    let mut salida = Workbook::new();
    hoja_para_llenar(salida.add_worksheet(), libro)?;
    hoja_de_codigos(salida.add_worksheet(), &libro.bienes)?;
    hoja_de_instrucciones(salida.add_worksheet(), &libro.columnas)?;
    salida.save_to_buffer()
}

impl GeneradorPlanillas for GeneradorXlsx {
    fn generar(&self, libro: &LibroPlantilla) -> AppResult<Vec<u8>> {
        armar(libro).map_err(no_generado)
    }
}

#[cfg(test)]
mod tests {
    use application::puertos::LectorPlanillas;
    use domain::TipoArchivo;

    use super::*;
    use crate::LectorCsvXlsx;

    fn libro() -> LibroPlantilla {
        let columna = |nombre, tipo| ColumnaPlantilla {
            nombre,
            tipo,
            ayuda: "",
        };
        LibroPlantilla {
            hoja: "censo",
            columnas: vec![
                columna("codigo", TipoColumna::CodigoBien),
                columna("agrupacion", TipoColumna::AgrupacionDelBien),
                columna("numero", TipoColumna::NumeroDelBien),
                columna("documento", TipoColumna::Texto),
                columna("residente", TipoColumna::Opciones(vec!["si", "no"])),
            ],
            bienes: vec![BienAyuda {
                codigo: "T1-101".into(),
                agrupacion: Some("T1".into()),
                numero: Some("101".into()),
                tipo: "apartamento",
            }],
            filas: 20,
        }
    }

    #[test]
    fn la_plantilla_sin_llenar_solo_tiene_encabezados() {
        let contenido = GeneradorXlsx.generar(&libro()).expect("genera");
        let filas = LectorCsvXlsx
            .leer(TipoArchivo::Xlsx, &contenido)
            .expect("legible");
        assert_eq!(
            filas[0],
            ["codigo", "agrupacion", "numero", "documento", "residente"]
        );
        // Las filas preparadas con fórmulas no cuentan como datos.
        assert!(
            filas[1..]
                .iter()
                .all(|f| f.iter().all(|c| c.trim().is_empty())),
            "{:?}",
            filas.get(1)
        );
    }
}
