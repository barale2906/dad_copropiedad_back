//! Documentos PDF de la asamblea: el acta y la hoja de rótulos de código de barras.
//! Implementación: `crates/infra-pdf` (Typst).
//!
//! Los datos llegan **ya calculados** (quórum, escrutinios, detalle nominal): el generador solo
//! da formato y no decide nada. Se serializan a JSON para la plantilla.

use std::future::Future;

use chrono::{DateTime, Utc};
use domain::Escrutinio;
use rust_decimal::Decimal;
use serde::Serialize;

use crate::AppResult;

/// Una foto del quórum en el acta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuorumActa {
    pub momento: String,
    pub hora: String,
    pub coeficiente: Decimal,
    pub porcentaje_coeficiente: Decimal,
    pub unidades: u32,
    pub unidades_total: u32,
    pub asistentes: u32,
}

/// Asistente en el acta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AsistenteActa {
    pub nombre: String,
    pub bienes: Vec<String>,
    pub coeficiente: Decimal,
    /// Bienes que representa por poder.
    pub poderes: Vec<String>,
    pub entrada: String,
    /// Salidas con hora y motivo.
    pub salidas: Vec<String>,
}

/// Quién autorizó recibir gente después de cerrar el registro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AutorizacionActa {
    pub hora: String,
    /// `Reapertura del registro` o `Ingreso tardío de <asistente>`.
    pub motivo: String,
    pub autorizado_por: String,
    pub comentario: Option<String>,
}

/// Una fila del detalle nominal (bien → opción).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VotoActa {
    pub bien: String,
    pub coeficiente: Decimal,
    pub opcion: String,
    pub canal: String,
    pub hora: String,
    pub apoderado: bool,
}

/// Pregunta en el acta.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PreguntaActa {
    pub orden: u16,
    pub enunciado: String,
    pub tipo: String,
    pub tipo_voto: String,
    pub abierta: Option<String>,
    pub cerrada: Option<String>,
    pub escrutinio: Option<Escrutinio>,
    pub decision: String,
    /// Solo en votaciones nominales (en reservadas, solo totales).
    pub detalle: Vec<VotoActa>,
    /// Elegidos por plancha (elecciones).
    pub elegidos: Vec<String>,
}

/// Datos completos del acta.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DatosActa {
    pub copropiedad: String,
    pub nit: Option<String>,
    pub titulo: String,
    pub tipo: String,
    pub convocatoria: String,
    pub modalidad: String,
    pub lugar: Option<String>,
    pub fecha: String,
    pub instalada: Option<String>,
    pub cerrada: Option<String>,
    pub orden_del_dia: Vec<String>,
    pub quorum: Vec<QuorumActa>,
    pub asistentes: Vec<AsistenteActa>,
    /// Reaperturas del registro e ingresos tardíos, en orden cronológico.
    pub autorizaciones: Vec<AutorizacionActa>,
    pub morosos: Vec<String>,
    pub efecto_mora: String,
    pub preguntas: Vec<PreguntaActa>,
    /// Advertencias para el acta (decisiones por unidades, efecto de la mora…).
    pub advertencias: Vec<String>,
    pub generada: String,
}

/// Hoja de rótulos para imprimir (paquetes genéricos numerados).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HojaRotulos {
    pub titulo: String,
    /// Códigos en orden; cada uno se imprime [`Self::copias`] veces seguidas.
    pub codigos: Vec<String>,
    /// Ejemplares idénticos de cada código (uno por pregunta que se vota en papel). Mínimo 1.
    pub copias: u32,
    /// Rótulos por línea. Cada número empieza en una línea nueva; con tantos por línea como
    /// ejemplares, cada línea es un número. De ello depende el ancho de las barras.
    pub por_fila: u32,
}

/// Documento tabular (libros del censo a una fecha de corte). Las celdas llegan como texto ya
/// formateado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TablaPdf {
    pub titulo: String,
    pub copropiedad: String,
    /// Línea bajo el título (p. ej. la fecha de corte).
    pub subtitulo: String,
    pub columnas: Vec<String>,
    pub filas: Vec<Vec<String>>,
    pub generada: String,
    /// Texto del código QR que va en todas las páginas (representación gráfica de un documento
    /// electrónico: la consulta del CUFE en la DIAN).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qr: Option<String>,
    /// Línea al pie de todas las páginas (p. ej. fabricante y software de facturación).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pie: Option<String>,
}

/// Renglón de la planilla de firmas: un bien privado del padrón.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FilaFirma {
    pub bien: String,
    /// Coeficiente como porcentaje (`2.5000`).
    pub coeficiente: String,
    /// Propietario o representante al convocar; vacío si el bien no tiene.
    pub representante: String,
}

/// Planilla de asistencia que se firma en la sala (una línea por bien privado).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlanillaFirmas {
    pub copropiedad: String,
    /// Título de la reunión.
    pub reunion: String,
    /// Fecha y hora local de la reunión.
    pub fecha: String,
    pub lugar: String,
    pub filas: Vec<FilaFirma>,
    /// Cuándo se generó, en hora local.
    pub generada: String,
}

/// Un bien con su código de registro, tal como se imprime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BienConCodigo {
    /// Código del bien privado (`T1-1101`).
    pub bien: String,
    /// Código de registro de esa asamblea.
    pub codigo: String,
}

/// Tarjeta de un propietario: sus bienes con el código de cada uno.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TarjetaCodigos {
    /// Representante del padrón (o «Sin representante»).
    pub propietario: String,
    pub bienes: Vec<BienConCodigo>,
}

/// Hoja de códigos de registro para recortar y entregar a cada propietario (asambleas remotas y
/// mixtas).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HojaCodigos {
    pub copropiedad: String,
    /// Título de la reunión.
    pub reunion: String,
    /// Fecha y hora local de la reunión.
    pub fecha: String,
    /// Dirección de la página de registro; vacía si el servidor no tiene `WEB_URL_PUBLICA`.
    pub enlace: String,
    pub tarjetas: Vec<TarjetaCodigos>,
}

/// Generación de documentos PDF (actas, rótulos, libros del censo).
pub trait GeneradorActas: Send + Sync {
    /// PDF del acta.
    fn generar(&self, datos: &DatosActa) -> impl Future<Output = AppResult<Vec<u8>>> + Send;

    /// PDF con los rótulos en Code 128, listos para recortar.
    fn rotulos(&self, hoja: &HojaRotulos) -> impl Future<Output = AppResult<Vec<u8>>> + Send;

    /// PDF de la planilla de firmas de asistencia, con espacio para firmar cada renglón.
    fn planilla_firmas(
        &self,
        planilla: &PlanillaFirmas,
    ) -> impl Future<Output = AppResult<Vec<u8>>> + Send;

    /// PDF con una tarjeta por propietario con los códigos de registro de sus bienes.
    fn hoja_codigos(&self, hoja: &HojaCodigos) -> impl Future<Output = AppResult<Vec<u8>>> + Send;

    /// PDF horizontal con una tabla (libros del censo).
    fn tabla(&self, tabla: &TablaPdf) -> impl Future<Output = AppResult<Vec<u8>>> + Send;
}

/// Hora local legible (`2027-03-15 19:04`) para el acta.
pub fn hora_local(t: DateTime<Utc>, tz: domain::reserva::Tz) -> String {
    t.with_timezone(&tz).format("%Y-%m-%d %H:%M").to_string()
}
