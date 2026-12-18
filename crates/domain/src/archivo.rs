//! Archivos y adjuntos: tipo verificado por contenido, clasificación, nombre y clave lógica.
//!
//! Lo usan fotos de tickets, reglamento de propiedad horizontal, actas, contratos, creativos de
//! publicidad… Ningún módulo toca rutas de disco: todo pasa por el puerto `AlmacenArchivos` con
//! una [`ClaveArchivo`], que es igual en disco local y en S3. Así migrar de almacén es copiar
//! claves, no reescribir rutas.

use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{ArchivoId, DominioError, TenantId};

/// Tipos de archivo admitidos (lista blanca). Se detecta por los primeros bytes del contenido
/// (*magic bytes*), **nunca** por la extensión ni por el `Content-Type` que envía el cliente.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TipoArchivo {
    Pdf,
    Jpeg,
    Png,
    Webp,
    /// Fotos de iPhone.
    Heic,
    /// Planilla de texto separada por comas o punto y coma (solo importaciones).
    Csv,
    /// Libro de Excel (solo importaciones).
    Xlsx,
    /// XML de una factura o documento electrónico (solo por ese camino).
    Xml,
    /// Video corto MP4 de la proyección de una asamblea (solo por ese camino).
    Mp4,
    /// Video corto WebM de la proyección de una asamblea (solo por ese camino).
    Webm,
}

enum_texto!(TipoArchivo {
    Pdf => "application/pdf",
    Jpeg => "image/jpeg",
    Png => "image/png",
    Webp => "image/webp",
    Heic => "image/heic",
    Csv => "text/csv",
    Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    Xml => "application/xml",
    Mp4 => "video/mp4",
    Webm => "video/webm",
});

const MB: u64 = 1024 * 1024;

impl TipoArchivo {
    /// Tamaño máximo de cualquier archivo admitido (sirve de límite del cuerpo HTTP).
    pub const TAMANO_MAXIMO_GLOBAL: u64 = 25 * MB;

    /// Detecta el tipo por el contenido. `None` si no es un tipo admitido.
    pub fn detectar(contenido: &[u8]) -> Option<Self> {
        const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        // Marcas ISO-BMFF de HEIC/HEIF de imágenes (no se admite `mif1` a secas: también es AVIF).
        const MARCAS_HEIC: [&[u8]; 6] = [b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx"];

        if contenido.starts_with(b"%PDF-") {
            Some(Self::Pdf)
        } else if contenido.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Self::Jpeg)
        } else if contenido.starts_with(PNG) {
            Some(Self::Png)
        } else if contenido.len() >= 12
            && &contenido[..4] == b"RIFF"
            && &contenido[8..12] == b"WEBP"
        {
            Some(Self::Webp)
        } else if contenido.len() >= 12
            && &contenido[4..8] == b"ftyp"
            && MARCAS_HEIC.contains(&&contenido[8..12])
        {
            Some(Self::Heic)
        } else {
            None
        }
    }

    /// Tamaño máximo en bytes para este tipo.
    pub const fn tamano_maximo(self) -> u64 {
        match self {
            Self::Pdf => Self::TAMANO_MAXIMO_GLOBAL,
            Self::Jpeg
            | Self::Png
            | Self::Webp
            | Self::Heic
            | Self::Csv
            | Self::Xlsx
            | Self::Xml => 10 * MB,
            Self::Mp4 | Self::Webm => Self::TAMANO_MAXIMO_VIDEO,
        }
    }

    /// Extensión habitual (para el nombre de descarga si hiciera falta).
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::Webp => "webp",
            Self::Heic => "heic",
            Self::Csv => "csv",
            Self::Xlsx => "xlsx",
            Self::Xml => "xml",
            Self::Mp4 => "mp4",
            Self::Webm => "webm",
        }
    }

    /// Tamaño máximo de un video de la proyección: cortos y livianos, para que carguen rápido en
    /// el equipo de la sala y quepan en el límite del cuerpo HTTP.
    pub const TAMANO_MAXIMO_VIDEO: u64 = 24 * MB;

    /// Valida un video de la proyección por su contenido: MP4 (contenedor ISO-BMFF con marca de
    /// video, no las de imágenes HEIC) o WebM (cabecera EBML), de hasta
    /// [`Self::TAMANO_MAXIMO_VIDEO`]. Los videos no se admiten por el camino general
    /// ([`Self::validar`]).
    ///
    /// # Errors
    ///
    /// [`DominioError::ArchivoVacio`], [`DominioError::TipoArchivoNoAdmitido`] o
    /// [`DominioError::ArchivoDemasiadoGrande`].
    pub fn validar_video(contenido: &[u8]) -> Result<Self, DominioError> {
        // Marcas ISO-BMFF de video: `isom`/`iso2`… (genéricas), `mp41`/`mp42` y `avc1`.
        const MARCAS_MP4: [&[u8]; 6] = [b"isom", b"iso2", b"mp41", b"mp42", b"avc1", b"M4V "];
        const EBML: &[u8] = &[0x1A, 0x45, 0xDF, 0xA3];
        if contenido.is_empty() {
            return Err(DominioError::ArchivoVacio);
        }
        let tipo = if contenido.len() >= 12
            && &contenido[4..8] == b"ftyp"
            && MARCAS_MP4.contains(&&contenido[8..12])
        {
            Self::Mp4
        } else if contenido.starts_with(EBML) {
            Self::Webm
        } else {
            return Err(DominioError::TipoArchivoNoAdmitido);
        };
        if contenido.len() as u64 > Self::TAMANO_MAXIMO_VIDEO {
            return Err(DominioError::ArchivoDemasiadoGrande {
                maximo_bytes: Self::TAMANO_MAXIMO_VIDEO,
            });
        }
        Ok(tipo)
    }

    /// Tamaño máximo de una imagen de la publicidad (creativos y logos): se muestra en la app y en
    /// las pantallas del lobby, así que debe cargar rápido.
    pub const TAMANO_MAXIMO_IMAGEN_PUBLICIDAD: u64 = 2 * MB;

    /// Valida una imagen de la publicidad de la plataforma: JPEG, PNG o WebP (no HEIC, que los
    /// navegadores no muestran) de hasta [`Self::TAMANO_MAXIMO_IMAGEN_PUBLICIDAD`].
    ///
    /// # Errors
    ///
    /// Los de [`Self::validar`]; [`DominioError::TipoArchivoNoAdmitido`] si no es una de esas
    /// imágenes; [`DominioError::ArchivoDemasiadoGrande`] si pasa del máximo.
    pub fn validar_imagen_publicidad(contenido: &[u8]) -> Result<Self, DominioError> {
        let tipo = Self::validar(contenido)?;
        if !matches!(tipo, Self::Jpeg | Self::Png | Self::Webp) {
            return Err(DominioError::TipoArchivoNoAdmitido);
        }
        if contenido.len() as u64 > Self::TAMANO_MAXIMO_IMAGEN_PUBLICIDAD {
            return Err(DominioError::ArchivoDemasiadoGrande {
                maximo_bytes: Self::TAMANO_MAXIMO_IMAGEN_PUBLICIDAD,
            });
        }
        Ok(tipo)
    }

    /// Valida un contenido subido: no vacío, de un tipo admitido y dentro del tamaño máximo.
    ///
    /// # Errors
    ///
    /// [`DominioError::ArchivoVacio`], [`DominioError::TipoArchivoNoAdmitido`] o
    /// [`DominioError::ArchivoDemasiadoGrande`].
    pub fn validar(contenido: &[u8]) -> Result<Self, DominioError> {
        if contenido.is_empty() {
            return Err(DominioError::ArchivoVacio);
        }
        let tipo = Self::detectar(contenido).ok_or(DominioError::TipoArchivoNoAdmitido)?;
        if contenido.len() as u64 > tipo.tamano_maximo() {
            return Err(DominioError::ArchivoDemasiadoGrande {
                maximo_bytes: tipo.tamano_maximo(),
            });
        }
        Ok(tipo)
    }
}

impl TipoArchivo {
    /// Detecta una planilla por el contenido: XLSX (contenedor ZIP con la carpeta `xl/`) o CSV
    /// (texto UTF-8 sin bytes nulos ni caracteres de control, salvo tabulador y saltos de línea).
    pub fn detectar_planilla(contenido: &[u8]) -> Option<Self> {
        if contenido.starts_with(b"PK\x03\x04") {
            return contenido
                .windows(3)
                .any(|w| w == b"xl/")
                .then_some(Self::Xlsx);
        }
        let texto = std::str::from_utf8(contenido).ok()?;
        let es_texto = texto
            .chars()
            .all(|c| !c.is_control() || matches!(c, '\t' | '\r' | '\n'));
        (es_texto && !texto.trim().is_empty()).then_some(Self::Csv)
    }

    /// Valida una planilla para importar: no vacía, CSV o XLSX y dentro del tamaño máximo.
    /// Las planillas **solo** se aceptan por este camino, nunca como adjuntos generales.
    ///
    /// # Errors
    ///
    /// [`DominioError::ArchivoVacio`], [`DominioError::TipoArchivoNoAdmitido`] o
    /// [`DominioError::ArchivoDemasiadoGrande`].
    pub fn validar_planilla(contenido: &[u8]) -> Result<Self, DominioError> {
        if contenido.is_empty() {
            return Err(DominioError::ArchivoVacio);
        }
        let tipo = Self::detectar_planilla(contenido).ok_or(DominioError::TipoArchivoNoAdmitido)?;
        if contenido.len() as u64 > tipo.tamano_maximo() {
            return Err(DominioError::ArchivoDemasiadoGrande {
                maximo_bytes: tipo.tamano_maximo(),
            });
        }
        Ok(tipo)
    }
}

impl TipoArchivo {
    /// Valida un XML de documento electrónico: no vacío, texto UTF-8 que empieza por una
    /// declaración o un elemento XML y dentro del tamaño máximo. Solo se acepta por el camino
    /// de la facturación electrónica, nunca como adjunto general.
    ///
    /// # Errors
    ///
    /// [`DominioError::ArchivoVacio`], [`DominioError::TipoArchivoNoAdmitido`] o
    /// [`DominioError::ArchivoDemasiadoGrande`].
    pub fn validar_xml(contenido: &[u8]) -> Result<Self, DominioError> {
        if contenido.is_empty() {
            return Err(DominioError::ArchivoVacio);
        }
        let sin_bom = contenido.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(contenido);
        let texto =
            std::str::from_utf8(sin_bom).map_err(|_| DominioError::TipoArchivoNoAdmitido)?;
        if !texto.trim_start().starts_with('<') {
            return Err(DominioError::TipoArchivoNoAdmitido);
        }
        if contenido.len() as u64 > Self::Xml.tamano_maximo() {
            return Err(DominioError::ArchivoDemasiadoGrande {
                maximo_bytes: Self::Xml.tamano_maximo(),
            });
        }
        Ok(Self::Xml)
    }
}

/// Sensibilidad del archivo (Ley 1581): define quién puede verlo y cuánto se protege.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClasificacionArchivo {
    /// Cualquiera con acceso a la copropiedad (reglamento, circulares).
    Publico,
    /// Solo la administración y los órganos de la copropiedad (contratos, cotizaciones).
    Interno,
    /// Contiene datos personales (fotos de un ticket, carné de vacunas de una mascota).
    Personal,
    /// Datos sensibles (art. 5 Ley 1581): salud, biometría, menores de edad.
    Sensible,
}

enum_texto!(ClasificacionArchivo {
    Publico => "publico",
    Interno => "interno",
    Personal => "personal",
    Sensible => "sensible",
});

/// Dónde están físicamente los bytes de un archivo. El texto es contrato con `archivos.almacen`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Almacen {
    /// Disco del VPS (`ARCHIVOS_DIR`).
    Local,
    /// Almacenamiento compatible con S3 (previsto).
    S3,
}

enum_texto!(Almacen {
    Local => "local",
    S3 => "s3",
});

/// Nombre original del archivo, para mostrarlo y para la descarga: sin separadores de ruta ni
/// caracteres de control, de 1 a 255 caracteres.
///
/// Puede contener datos personales ("cedula_juan_perez.pdf"): `Debug` lo oculta y no se audita.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct NombreArchivo(String);

impl NombreArchivo {
    /// Caracteres máximos del nombre.
    pub const LONGITUD_MAXIMA: usize = 255;

    /// # Errors
    ///
    /// [`DominioError::NombreArchivoInvalido`] si queda vacío, es demasiado largo o contiene
    /// `/`, `\` o caracteres de control.
    pub fn new(valor: &str) -> Result<Self, DominioError> {
        let valor = valor.trim();
        let valido = !valor.is_empty()
            && valor.chars().count() <= Self::LONGITUD_MAXIMA
            && !valor
                .chars()
                .any(|c| c.is_control() || c == '/' || c == '\\');
        if valido {
            Ok(Self(valor.to_owned()))
        } else {
            Err(DominioError::NombreArchivoInvalido)
        }
    }

    /// Nombre normalizado.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for NombreArchivo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NombreArchivo(<oculto>)")
    }
}

impl TryFrom<String> for NombreArchivo {
    type Error = DominioError;

    fn try_from(valor: String) -> Result<Self, Self::Error> {
        Self::new(&valor)
    }
}

impl From<NombreArchivo> for String {
    fn from(n: NombreArchivo) -> Self {
        n.0
    }
}

/// Clave lógica de un archivo en cualquier almacén: `{tenant}/{aa}/{bb}/{archivo}`, donde `aa` y
/// `bb` son los cuatro últimos dígitos hexadecimales del id (parte aleatoria del UUID v7) y
/// reparten los archivos en carpetas pequeñas.
///
/// Solo se construye a partir de ids o validando el formato exacto: nunca contiene `..`, rutas
/// absolutas ni texto del usuario, así que es segura como ruta de disco y como clave de S3.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ClaveArchivo(String);

impl ClaveArchivo {
    /// Clave del archivo `archivo` de la copropiedad `tenant`.
    pub fn new(tenant: TenantId, archivo: ArchivoId) -> Self {
        let id = archivo.as_uuid().simple().to_string();
        Self(format!(
            "{}/{}/{}/{}",
            tenant.as_uuid().hyphenated(),
            &id[28..30],
            &id[30..32],
            archivo.as_uuid().hyphenated()
        ))
    }

    /// Clave de un archivo de la **plataforma** (imágenes de la publicidad, logos): va en la
    /// carpeta del UUID nulo, que ninguna entidad puede tener (sus ids son UUID v7).
    pub fn de_plataforma(archivo: ArchivoId) -> Self {
        Self::new(TenantId::from_uuid(Uuid::nil()), archivo)
    }

    /// Valida una clave leída de la base de datos o de una URL firmada.
    ///
    /// # Errors
    ///
    /// [`DominioError::ClaveArchivoInvalida`] si no tiene exactamente el formato de
    /// [`ClaveArchivo::new`].
    pub fn parse(valor: &str) -> Result<Self, DominioError> {
        let mut partes = valor.split('/');
        let (Some(tenant), Some(_), Some(_), Some(archivo), None) = (
            partes.next(),
            partes.next(),
            partes.next(),
            partes.next(),
            partes.next(),
        ) else {
            return Err(DominioError::ClaveArchivoInvalida);
        };
        let tenant = Uuid::try_parse(tenant).map_err(|_| DominioError::ClaveArchivoInvalida)?;
        let archivo = Uuid::try_parse(archivo).map_err(|_| DominioError::ClaveArchivoInvalida)?;
        let clave = Self::new(TenantId::from_uuid(tenant), ArchivoId::from_uuid(archivo));
        // Compara con la forma canónica: descarta mayúsculas, llaves y carpetas que no cuadren.
        if clave.0 == valor {
            Ok(clave)
        } else {
            Err(DominioError::ClaveArchivoInvalida)
        }
    }

    /// Clave lógica en el almacén (nunca una ruta absoluta).
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ClaveArchivo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn con_relleno(cabecera: &[u8]) -> Vec<u8> {
        let mut v = cabecera.to_vec();
        v.extend_from_slice(&[0u8; 32]);
        v
    }

    #[test]
    fn detecta_cada_tipo_admitido_por_su_contenido() {
        let casos: [(&[u8], TipoArchivo); 5] = [
            (b"%PDF-1.7\n", TipoArchivo::Pdf),
            (&[0xFF, 0xD8, 0xFF, 0xE0], TipoArchivo::Jpeg),
            (
                &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
                TipoArchivo::Png,
            ),
            (b"RIFF\x24\0\0\0WEBPVP8 ", TipoArchivo::Webp),
            (b"\0\0\0\x18ftypheic\0\0\0\0", TipoArchivo::Heic),
        ];
        for (cabecera, tipo) in casos {
            assert_eq!(TipoArchivo::detectar(&con_relleno(cabecera)), Some(tipo));
        }
    }

    #[test]
    fn rechaza_tipos_no_admitidos_aunque_se_llamen_pdf() {
        for contenido in [
            &b"MZ\x90\0ejecutable de windows"[..],
            b"<html><script>alert(1)</script>",
            b"PK\x03\x04 un zip o un docx",
            b"\0\0\0\x18ftypavif\0\0\0\0", // AVIF: no está en la lista blanca
            b"GIF89a",
        ] {
            assert_eq!(TipoArchivo::detectar(contenido), None);
            assert_eq!(
                TipoArchivo::validar(contenido),
                Err(DominioError::TipoArchivoNoAdmitido)
            );
        }
    }

    #[test]
    fn valida_vacio_y_tamano_maximo_por_tipo() {
        assert_eq!(TipoArchivo::validar(&[]), Err(DominioError::ArchivoVacio));

        let mut png = con_relleno(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        png.resize(10 * 1024 * 1024 + 1, 0);
        assert_eq!(
            TipoArchivo::validar(&png),
            Err(DominioError::ArchivoDemasiadoGrande {
                maximo_bytes: 10 * 1024 * 1024
            })
        );

        // El mismo tamaño en PDF sí cabe.
        let mut pdf = b"%PDF-1.7\n".to_vec();
        pdf.resize(png.len(), 0);
        assert_eq!(TipoArchivo::validar(&pdf), Ok(TipoArchivo::Pdf));
    }

    #[test]
    fn texto_persistido_es_el_tipo_mime() {
        assert_eq!(TipoArchivo::Pdf.as_str(), "application/pdf");
        assert_eq!(TipoArchivo::try_from("image/heic"), Ok(TipoArchivo::Heic));
        assert!(TipoArchivo::try_from("text/html").is_err());
    }

    #[test]
    fn clave_tiene_tenant_carpetas_e_id() {
        let tenant = TenantId::from_uuid(
            Uuid::try_parse("0190c1a2-0000-7000-8000-000000000001").expect("uuid"),
        );
        let archivo = ArchivoId::from_uuid(
            Uuid::try_parse("0190c1a2-1111-7000-8000-00000000abcd").expect("uuid"),
        );

        let clave = ClaveArchivo::new(tenant, archivo);

        assert_eq!(
            clave.as_str(),
            "0190c1a2-0000-7000-8000-000000000001/ab/cd/0190c1a2-1111-7000-8000-00000000abcd"
        );
        assert_eq!(ClaveArchivo::parse(clave.as_str()), Ok(clave));
    }

    #[test]
    fn clave_rechaza_cualquier_otra_forma() {
        let valida = ClaveArchivo::new(TenantId::nuevo(), ArchivoId::nuevo());
        let mayusculas = valida.as_str().to_uppercase();
        let sin_carpetas = valida.as_str().replacen('/', "/00/00/", 1);
        for invalida in [
            "",
            "../../etc/passwd",
            "/0190c1a2-0000-7000-8000-000000000001/ab/cd/x",
            "0190c1a2-0000-7000-8000-000000000001/00/00/0190c1a2-1111-7000-8000-00000000abcd",
            mayusculas.as_str(),
            sin_carpetas.as_str(),
        ] {
            assert_eq!(
                ClaveArchivo::parse(invalida),
                Err(DominioError::ClaveArchivoInvalida),
                "{invalida:?}"
            );
        }
    }

    #[test]
    fn nombre_sin_rutas_ni_control_y_oculto_en_debug() {
        let nombre = NombreArchivo::new("  Acta asamblea 2026.pdf ").expect("válido");
        assert_eq!(nombre.as_str(), "Acta asamblea 2026.pdf");
        assert!(!format!("{nombre:?}").contains("Acta"));

        for invalido in ["", "   ", "../secreto.pdf", "a\\b.pdf", "linea\nnueva.pdf"] {
            assert_eq!(
                NombreArchivo::new(invalido),
                Err(DominioError::NombreArchivoInvalido),
                "{invalido:?}"
            );
        }
        assert!(NombreArchivo::new(&"ñ".repeat(255)).is_ok());
        assert!(NombreArchivo::new(&"ñ".repeat(256)).is_err());
    }
}

#[cfg(test)]
mod pruebas_planillas {
    use super::*;

    #[test]
    fn planillas_solo_se_aceptan_por_su_camino() {
        let csv = "numero;coeficiente\n101;0,5 %\n".as_bytes();
        assert_eq!(TipoArchivo::validar_planilla(csv), Ok(TipoArchivo::Csv));
        assert_eq!(
            TipoArchivo::validar(csv),
            Err(DominioError::TipoArchivoNoAdmitido)
        );
        let xlsx = b"PK\x03\x04....[Content_Types].xml....xl/workbook.xml";
        assert_eq!(TipoArchivo::validar_planilla(xlsx), Ok(TipoArchivo::Xlsx));
    }

    #[test]
    fn rechaza_binarios_y_zip_que_no_son_excel() {
        assert_eq!(
            TipoArchivo::validar_planilla(b"PK\x03\x04 documento.docx word/"),
            Err(DominioError::TipoArchivoNoAdmitido)
        );
        assert_eq!(
            TipoArchivo::validar_planilla(b"%PDF-1.7\x00\x01"),
            Err(DominioError::TipoArchivoNoAdmitido)
        );
        assert_eq!(
            TipoArchivo::validar_planilla(b""),
            Err(DominioError::ArchivoVacio)
        );
    }

    #[test]
    fn la_publicidad_solo_acepta_imagenes_livianas_que_muestra_un_navegador() {
        let png = [
            &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A][..],
            &[0; 16],
        ]
        .concat();
        assert_eq!(
            TipoArchivo::validar_imagen_publicidad(&png),
            Ok(TipoArchivo::Png)
        );
        assert_eq!(
            TipoArchivo::validar_imagen_publicidad(b"%PDF-1.7\x00\x01"),
            Err(DominioError::TipoArchivoNoAdmitido)
        );
        let grande = [&png[..], &vec![0; 2 * 1024 * 1024][..]].concat();
        assert!(matches!(
            TipoArchivo::validar_imagen_publicidad(&grande),
            Err(DominioError::ArchivoDemasiadoGrande { .. })
        ));
    }

    fn mp4(marca: &[u8; 4]) -> Vec<u8> {
        [&[0, 0, 0, 0x18][..], b"ftyp", marca, &[0; 16][..]].concat()
    }

    #[test]
    fn un_video_se_reconoce_por_el_contenido_y_solo_por_su_camino() {
        assert_eq!(
            TipoArchivo::validar_video(&mp4(b"isom")),
            Ok(TipoArchivo::Mp4)
        );
        assert_eq!(
            TipoArchivo::validar_video(&mp4(b"mp42")),
            Ok(TipoArchivo::Mp4)
        );
        assert_eq!(
            TipoArchivo::validar_video(&[&[0x1A, 0x45, 0xDF, 0xA3][..], &[0; 16][..]].concat()),
            Ok(TipoArchivo::Webm)
        );
        // Las imágenes HEIC también son ISO-BMFF y no son videos; un PDF tampoco.
        assert_eq!(
            TipoArchivo::validar_video(&mp4(b"heic")),
            Err(DominioError::TipoArchivoNoAdmitido)
        );
        assert_eq!(
            TipoArchivo::validar_video(b"%PDF-1.7\x00\x01"),
            Err(DominioError::TipoArchivoNoAdmitido)
        );
        assert_eq!(
            TipoArchivo::validar_video(b""),
            Err(DominioError::ArchivoVacio)
        );
        // Por el camino general (documentos, fotos) un video no entra.
        assert_eq!(
            TipoArchivo::validar(&mp4(b"isom")),
            Err(DominioError::TipoArchivoNoAdmitido)
        );
    }

    #[test]
    fn un_video_pasado_del_maximo_se_rechaza() {
        let grande = [
            &mp4(b"isom")[..],
            &vec![0; usize::try_from(TipoArchivo::TAMANO_MAXIMO_VIDEO).unwrap_or(0)][..],
        ]
        .concat();
        assert!(matches!(
            TipoArchivo::validar_video(&grande),
            Err(DominioError::ArchivoDemasiadoGrande { .. })
        ));
        assert_eq!(TipoArchivo::Mp4.as_str(), "video/mp4");
        assert_eq!(TipoArchivo::Webm.extension(), "webm");
    }

    #[test]
    fn la_clave_de_la_plataforma_va_en_su_propia_carpeta_y_se_puede_leer() {
        let id = ArchivoId::nuevo();
        let clave = ClaveArchivo::de_plataforma(id);

        assert!(
            clave
                .as_str()
                .starts_with("00000000-0000-0000-0000-000000000000/")
        );
        assert_eq!(ClaveArchivo::parse(clave.as_str()), Ok(clave));
    }
}
