//! Planillas (CSV o XLSX): su lectura la usan las importaciones de la PH y los extractos
//! bancarios del núcleo contable, por eso vive fuera de ambos. También se generan las plantillas
//! XLSX que se descargan para llenar.

use domain::TipoArchivo;

use crate::AppResult;

/// Lector de planillas: convierte un CSV o XLSX en filas de texto (la primera, los
/// encabezados). Solo CPU, sin IO: por eso es síncrono.
pub trait LectorPlanillas: Send + Sync {
    /// # Errors
    ///
    /// [`crate::AppError::Validacion`] si el archivo no se puede leer como planilla.
    fn leer(&self, tipo: TipoArchivo, contenido: &[u8]) -> AppResult<Vec<Vec<String>>>;
}

/// Qué se escribe en una columna de una plantilla.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TipoColumna {
    /// Lista desplegable con los códigos de los bienes de la hoja de ayuda.
    CodigoBien,
    /// Fórmula: la agrupación del bien elegido.
    AgrupacionDelBien,
    /// Fórmula: el número del bien elegido.
    NumeroDelBien,
    /// Lista desplegable de valores fijos.
    Opciones(Vec<&'static str>),
    /// Se escribe como texto (documentos, teléfonos, placas): la hoja no lo convierte.
    Texto,
    /// Fecha, mostrada como `AAAA-MM-DD`.
    Fecha,
    /// Sin formato.
    Libre,
}

/// Columna de una plantilla.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnaPlantilla {
    /// Encabezado que reconoce la importación.
    pub nombre: &'static str,
    pub tipo: TipoColumna,
    /// Qué escribir (hoja de instrucciones).
    pub ayuda: &'static str,
}

/// Bien privado de la hoja de ayuda. No lleva datos de personas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BienAyuda {
    pub codigo: String,
    pub agrupacion: Option<String>,
    pub numero: Option<String>,
    pub tipo: &'static str,
}

/// Libro a generar: la hoja para llenar (la primera, la que lee la importación), la hoja de
/// códigos y la de instrucciones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibroPlantilla {
    /// Nombre de la hoja para llenar.
    pub hoja: &'static str,
    pub columnas: Vec<ColumnaPlantilla>,
    pub bienes: Vec<BienAyuda>,
    /// Filas preparadas con listas y fórmulas.
    pub filas: u32,
}

/// Generador de plantillas XLSX. Solo CPU, sin IO: por eso es síncrono.
pub trait GeneradorPlanillas: Send + Sync {
    /// # Errors
    ///
    /// [`crate::AppError`] si no se puede armar el libro.
    fn generar(&self, libro: &LibroPlantilla) -> AppResult<Vec<u8>>;
}
