//! Generación de PDF con Typst (como librería): el acta de la asamblea y la hoja de rótulos de
//! código de barras y los libros del censo (tabla). Implementa [`application::puertos::GeneradorActas`]. También genera el QR
//! de las visitas en PNG ([`GeneradorQrPng`], puerto `GeneradorImagenQr`).
//!
//! Lineamientos:
//! - Las plantillas Typst están versionadas en `plantillas/` y se embeben al compilar.
//! - El adaptador solo inyecta datos **ya calculados** ([`DatosActa`], [`HojaRotulos`]) como
//!   un archivo virtual `datos.json`: no decide quórum ni resultados.
//! - Fuentes embebidas (`typst-assets`): el PDF sale igual en cualquier servidor, sin depender
//!   de las fuentes instaladas.
//! - Compilar es trabajo de CPU: se hace en `spawn_blocking`, nunca en la ruta de votación.

mod code128;
mod mundo;
mod qr;

use application::{
    AppError, AppResult,
    puertos::{
        GeneradorActas,
        actas::{DatosActa, HojaCodigos, HojaRotulos, PlanillaFirmas, TablaPdf},
    },
};
use serde_json::json;

pub use code128::modulos as code128;
pub use qr::GeneradorQrPng;

const PLANTILLA_ACTA: &str = include_str!("../plantillas/acta.typ");
const PLANTILLA_ROTULOS: &str = include_str!("../plantillas/rotulos.typ");
const PLANTILLA_FIRMAS: &str = include_str!("../plantillas/firmas.typ");
const PLANTILLA_CODIGOS: &str = include_str!("../plantillas/codigos.typ");
const PLANTILLA_TABLA: &str = include_str!("../plantillas/tabla.typ");

/// Generador de PDF con Typst.
#[derive(Debug, Clone, Copy, Default)]
pub struct GeneradorTypst;

async fn compilar(plantilla: &'static str, datos: serde_json::Value) -> AppResult<Vec<u8>> {
    let datos = serde_json::to_vec(&datos).map_err(AppError::infra)?;
    tokio::task::spawn_blocking(move || mundo::compilar(plantilla, datos))
        .await
        .map_err(AppError::infra)?
}

/// Cómo se acomodan los rótulos según cuántos caben por línea: el ancho de las barras se ajusta
/// para que el código más largo quepa en su celda. La hoja no cambia de orientación.
struct DisposicionRotulos {
    /// Ancho de la barra más fina, en milímetros.
    modulo_mm: f64,
    texto_pt: u32,
}

impl DisposicionRotulos {
    /// Ancho mínimo de la barra fina que leen los lectores de código de barras (mm).
    const MODULO_MINIMO_MM: f64 = 0.15;
    /// Ancho máximo: más grueso no mejora la lectura y desperdicia la celda (mm).
    const MODULO_MAXIMO_MM: f64 = 0.45;

    fn calcular(por_fila: u32, rotulos: &[(String, Vec<u8>)]) -> AppResult<Self> {
        let columnas = f64::from(por_fila.max(1));
        // Carta vertical: 215.9 mm menos márgenes de 1 cm, separación y relleno de cada celda.
        let (ancho_pagina, margenes, separacion, relleno) = (215.9, 20.0, 3.0, 5.0);
        let celda = (ancho_pagina - margenes - separacion * (columnas - 1.0)) / columnas;
        // Barras más las zonas de silencio de 10 módulos a cada lado.
        let modulos = rotulos
            .iter()
            .map(|(_, m)| m.iter().map(|&w| u32::from(w)).sum::<u32>())
            .max()
            .unwrap_or(0);
        let modulo_mm =
            ((celda - relleno) / (f64::from(modulos) + 20.0)).min(Self::MODULO_MAXIMO_MM);
        if modulo_mm < Self::MODULO_MINIMO_MM {
            return Err(AppError::Validacion(format!(
                "con {por_fila} rótulos por línea las barras quedan muy finas para leerse: use menos por línea o un prefijo más corto (o ninguno)"
            )));
        }
        Ok(Self {
            modulo_mm,
            texto_pt: match por_fila {
                0..=3 => 12,
                4 => 11,
                _ => 9,
            },
        })
    }
}

impl GeneradorActas for GeneradorTypst {
    async fn generar(&self, datos: &DatosActa) -> AppResult<Vec<u8>> {
        compilar(
            PLANTILLA_ACTA,
            serde_json::to_value(datos).map_err(AppError::infra)?,
        )
        .await
    }

    async fn rotulos(&self, hoja: &HojaRotulos) -> AppResult<Vec<u8>> {
        let rotulos: Vec<(String, Vec<u8>)> = hoja
            .codigos
            .iter()
            .map(|c| {
                code128::modulos(c).map(|m| (c.clone(), m)).ok_or_else(|| {
                    AppError::Validacion(format!("«{c}» no se puede codificar en Code 128"))
                })
            })
            .collect::<AppResult<_>>()?;
        let disposicion = DisposicionRotulos::calcular(hoja.por_fila, &rotulos)?;
        // Cada código se repite `copias` veces y empieza en una línea nueva: quien vota en papel
        // recibe todos los ejemplares de su número juntos (uno por pregunta).
        let por_fila = hoja.por_fila.max(1) as usize;
        let copias = hoja.copias.max(1) as usize;
        let lineas = copias.div_ceil(por_fila);
        let celdas: Vec<serde_json::Value> = rotulos
            .iter()
            .flat_map(|(codigo, modulos)| {
                (0..lineas * por_fila).map(move |i| {
                    if i < copias {
                        json!({ "codigo": codigo, "modulos": modulos })
                    } else {
                        serde_json::Value::Null
                    }
                })
            })
            .collect();
        compilar(
            PLANTILLA_ROTULOS,
            json!({
                "titulo": hoja.titulo,
                "celdas": celdas,
                "por_fila": por_fila,
                "modulo_mm": disposicion.modulo_mm,
                "texto_pt": disposicion.texto_pt,
            }),
        )
        .await
    }

    async fn planilla_firmas(&self, planilla: &PlanillaFirmas) -> AppResult<Vec<u8>> {
        compilar(
            PLANTILLA_FIRMAS,
            serde_json::to_value(planilla).map_err(AppError::infra)?,
        )
        .await
    }

    async fn hoja_codigos(&self, hoja: &HojaCodigos) -> AppResult<Vec<u8>> {
        compilar(
            PLANTILLA_CODIGOS,
            serde_json::to_value(hoja).map_err(AppError::infra)?,
        )
        .await
    }

    async fn tabla(&self, tabla: &TablaPdf) -> AppResult<Vec<u8>> {
        let mut datos = serde_json::to_value(tabla).map_err(AppError::infra)?;
        if let Some(texto) = &tabla.qr {
            datos["qr_matriz"] =
                serde_json::to_value(qr::matriz(texto)?).map_err(AppError::infra)?;
        }
        compilar(PLANTILLA_TABLA, datos).await
    }
}

#[cfg(test)]
mod tests {
    use application::puertos::actas::{
        AsistenteActa, AutorizacionActa, PreguntaActa, QuorumActa, VotoActa,
    };
    use rust_decimal::Decimal;

    use application::puertos::actas::FilaFirma;

    use super::*;

    fn escrutinio() -> domain::Escrutinio {
        use domain::{
            BaseComputo, Conteo, EstadoPregunta, OpcionId, OpcionPregunta, Pregunta, PreguntaId,
            ReglaMayoria, ReunionId, TipoPregunta, TipoVoto, VotosOpcion,
        };
        let opciones: Vec<OpcionPregunta> = ["Sí", "No"]
            .iter()
            .zip(1..)
            .map(|(t, orden)| OpcionPregunta {
                id: OpcionId::nuevo(),
                orden,
                texto: (*t).into(),
                en_blanco: false,
            })
            .collect();
        let votos = vec![VotosOpcion {
            opcion_id: opciones[0].id,
            votos: Conteo::new(Decimal::new(30, 2), 1),
        }];
        let p = Pregunta {
            id: PreguntaId::nuevo(),
            reunion_id: ReunionId::nuevo(),
            enunciado: "¿Aprueba?".into(),
            tipo: TipoPregunta::SiNo,
            tipo_voto: TipoVoto::Nominal,
            base_computo: BaseComputo::Coeficiente,
            regla_mayoria: ReglaMayoria::Simple,
            max_selecciones: 1,
            cupos: None,
            cargo: None,
            estado: EstadoPregunta::Cerrada,
            opciones,
        };
        let hab = Conteo::new(Decimal::new(55, 2), 2);
        domain::Escrutinio::calcular(&p, hab, Conteo::new(Decimal::ONE, 5), hab, &votos, |_| None)
    }

    fn datos() -> DatosActa {
        DatosActa {
            copropiedad: "Conjunto Alameda".into(),
            nit: Some("900123456-7".into()),
            titulo: "Asamblea ordinaria 2027".into(),
            tipo: "ordinaria".into(),
            convocatoria: "primera".into(),
            modalidad: "presencial".into(),
            lugar: Some("Salón comunal".into()),
            fecha: "2027-03-15 19:00".into(),
            instalada: Some("2027-03-15 19:10".into()),
            cerrada: Some("2027-03-15 21:40".into()),
            orden_del_dia: vec!["1. Verificación del quórum".into(), "2. Presupuesto".into()],
            quorum: vec![QuorumActa {
                momento: "instalacion".into(),
                hora: "2027-03-15 19:10".into(),
                coeficiente: Decimal::new(55, 2),
                porcentaje_coeficiente: Decimal::new(55, 0),
                unidades: 2,
                unidades_total: 5,
                asistentes: 1,
            }],
            asistentes: vec![AsistenteActa {
                nombre: "Ana Pérez".into(),
                bienes: vec!["T1-101".into(), "T1-201".into()],
                coeficiente: Decimal::new(55, 2),
                poderes: vec!["T1-201 (pendiente)".into()],
                entrada: "2027-03-15 18:55".into(),
                salidas: vec!["2027-03-15 20:00 (se retiro)".into()],
            }],
            autorizaciones: vec![
                AutorizacionActa {
                    hora: "2027-03-15 19:30".into(),
                    motivo: "Reapertura del registro".into(),
                    autorizado_por: "Luis Mora, administrador".into(),
                    comentario: None,
                },
                AutorizacionActa {
                    hora: "2027-03-15 19:45".into(),
                    motivo: "Ingreso tardío de Ana Pérez".into(),
                    autorizado_por: "Eva Ruiz, presidenta".into(),
                    comentario: Some("Venía en camino".into()),
                },
            ],
            morosos: vec!["T1-301".into()],
            efecto_mora: "sin voto".into(),
            preguntas: vec![PreguntaActa {
                orden: 1,
                enunciado: "¿Aprueba el presupuesto 2027?".into(),
                tipo: "si no".into(),
                tipo_voto: "nominal".into(),
                abierta: Some("19:20".into()),
                cerrada: Some("19:25".into()),
                escrutinio: Some(escrutinio()),
                decision: "aprobada".into(),
                detalle: vec![VotoActa {
                    bien: "T1-101".into(),
                    coeficiente: Decimal::new(30, 2),
                    opcion: "Sí".into(),
                    canal: "whatsapp".into(),
                    hora: "19:21".into(),
                    apoderado: false,
                }],
                elegidos: vec!["Ana Pérez".into()],
            }],
            advertencias: vec!["Decisión por unidades".into()],
            generada: "2027-03-16 08:00".into(),
        }
    }

    #[tokio::test]
    async fn genera_el_acta_en_pdf() {
        let pdf = GeneradorTypst.generar(&datos()).await.expect("compila");
        assert!(pdf.starts_with(b"%PDF-"), "es un PDF");
        assert!(pdf.len() > 1000);
    }

    #[tokio::test]
    async fn genera_la_hoja_de_rotulos() {
        let hoja = HojaRotulos {
            titulo: "Conjunto Alameda".into(),
            codigos: (1..=30).map(|i| format!("R-{i:04}")).collect(),
            copias: 1,
            por_fila: 3,
        };
        let pdf = GeneradorTypst.rotulos(&hoja).await.expect("compila");
        assert!(pdf.starts_with(b"%PDF-"));
    }

    /// Páginas de un PDF: el `/Count` del árbol de páginas (el mayor, por si hay subárboles).
    fn paginas(pdf: &[u8]) -> usize {
        String::from_utf8_lossy(pdf)
            .split("/Type/Pages/Count ")
            .skip(1)
            .filter_map(|t| t.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok())
            .max()
            .unwrap_or(0)
    }

    #[tokio::test]
    async fn cada_numero_empieza_en_una_linea_nueva_y_los_ejemplares_ocupan_la_linea() {
        let hoja = |copias, por_fila| HojaRotulos {
            titulo: "Conjunto Alameda".into(),
            codigos: (1..=60).map(|i| format!("ASM{i:04}")).collect(),
            copias,
            por_fila,
        };
        // 6 ejemplares en líneas de 6: 60 líneas (una por número).
        let en_una_linea = GeneradorTypst.rotulos(&hoja(6, 6)).await.expect("compila");
        // 6 ejemplares en líneas de 3: dos líneas por número (120 líneas).
        let en_dos = GeneradorTypst.rotulos(&hoja(6, 3)).await.expect("compila");
        let una_copia = GeneradorTypst.rotulos(&hoja(1, 3)).await.expect("compila");

        assert!(
            paginas(&en_dos) > paginas(&en_una_linea),
            "dos líneas por número ocupan más hoja"
        );
        assert_eq!(
            paginas(&en_una_linea),
            paginas(&una_copia),
            "con uno o seis ejemplares por línea, un número ocupa una línea"
        );
    }

    #[tokio::test]
    async fn seis_por_linea_caben_con_un_codigo_habitual_sin_girar_la_hoja() {
        let hoja = HojaRotulos {
            titulo: "x".into(),
            codigos: (1..=3).map(|i| format!("ASM{i:04}")).collect(),
            copias: 6,
            por_fila: 6,
        };
        let pdf = GeneradorTypst.rotulos(&hoja).await.expect("compila");
        // Tres números en una línea cada uno: una sola hoja vertical (carta: 612 × 792 pt).
        assert_eq!(paginas(&pdf), 1);
        let sin_espacios: String = String::from_utf8_lossy(&pdf)
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        assert!(sin_espacios.contains("/MediaBox[00612792]"));
    }

    #[tokio::test]
    async fn con_demasiados_por_linea_las_barras_quedan_ilegibles_y_se_rechaza() {
        let hoja = HojaRotulos {
            titulo: "x".into(),
            codigos: vec!["ASM0001-LARGO-123456".into()],
            copias: 6,
            por_fila: 6,
        };
        assert!(matches!(
            GeneradorTypst.rotulos(&hoja).await,
            Err(AppError::Validacion(m)) if m.contains("menos por línea")
        ));
    }

    #[tokio::test]
    async fn la_hoja_de_codigos_lleva_una_tarjeta_por_propietario_y_cabe_en_varias_hojas() {
        use application::puertos::actas::{BienConCodigo, TarjetaCodigos};
        let tarjeta = |i: u32| TarjetaCodigos {
            propietario: format!("Propietario número {i}"),
            bienes: vec![
                BienConCodigo {
                    bien: format!("T1-{i}"),
                    codigo: "1025".into(),
                },
                BienConCodigo {
                    bien: format!("T2-{i}"),
                    codigo: "4471".into(),
                },
            ],
        };
        let hoja = |n: u32| HojaCodigos {
            copropiedad: "Alameda del Otoño".into(),
            reunion: "Asamblea Ordinaria 2026".into(),
            fecha: "2026-12-20 07:00".into(),
            enlace: "https://app.example/registro-asamblea/a/b".into(),
            tarjetas: (1..=n).map(tarjeta).collect(),
        };
        let pocas = GeneradorTypst
            .hoja_codigos(&hoja(4))
            .await
            .expect("compila");
        let muchas = GeneradorTypst
            .hoja_codigos(&hoja(80))
            .await
            .expect("compila");
        assert!(pocas.starts_with(b"%PDF-"));
        assert_eq!(paginas(&pocas), 1);
        assert!(paginas(&muchas) > 1, "80 tarjetas no caben en una hoja");
    }

    #[tokio::test]
    async fn rechaza_codigos_que_no_caben_en_code_128() {
        let hoja = HojaRotulos {
            titulo: "x".into(),
            codigos: vec!["Ñ".into()],
            copias: 1,
            por_fila: 3,
        };
        assert!(matches!(
            GeneradorTypst.rotulos(&hoja).await,
            Err(AppError::Validacion(_))
        ));
    }

    #[tokio::test]
    async fn genera_la_planilla_de_firmas_de_varias_paginas() {
        let planilla = PlanillaFirmas {
            copropiedad: "Conjunto Alameda".into(),
            reunion: "Asamblea ordinaria #1".into(),
            fecha: "2027-03-20 18:00".into(),
            lugar: String::new(),
            filas: (1..=60)
                .map(|i| FilaFirma {
                    bien: format!("T1-{i}"),
                    coeficiente: "1.6667".into(),
                    representante: "Ana Dueña *x*".into(),
                })
                .collect(),
            generada: "2027-03-20 10:00".into(),
        };

        let pdf = GeneradorTypst
            .planilla_firmas(&planilla)
            .await
            .expect("compila");

        assert!(pdf.starts_with(b"%PDF-"));
    }

    #[tokio::test]
    async fn genera_un_libro_en_tabla_aun_vacio() {
        let mut t = TablaPdf {
            titulo: "Libro de propietarios".into(),
            copropiedad: "Conjunto Alameda".into(),
            subtitulo: "Corte: 2026-11-10 10:00".into(),
            columnas: vec!["Bien privado".into(), "Titular".into(), "Porcentaje".into()],
            filas: vec![vec![
                "T1-101".into(),
                "Ana Dueña #1 *x*".into(),
                "100".into(),
            ]],
            generada: "2026-11-10 10:00".into(),
            qr: None,
            pie: None,
        };
        let pdf = GeneradorTypst.tabla(&t).await.expect("compila");
        assert!(pdf.starts_with(b"%PDF-"));
        t.filas.clear();
        let vacio = GeneradorTypst.tabla(&t).await.expect("compila vacío");
        assert!(vacio.starts_with(b"%PDF-"));
    }

    #[tokio::test]
    async fn la_representacion_grafica_lleva_qr_y_pie_en_cada_pagina() {
        let t = TablaPdf {
            titulo: "Factura electrónica FE1".into(),
            copropiedad: "GISLA SAS · NIT 901713998-3".into(),
            subtitulo: "Cliente · CUFE abc".into(),
            columnas: vec!["Descripción".into(), "Total".into()],
            filas: (0..80)
                .map(|i| vec![format!("Línea {i}"), "1000".into()])
                .collect(),
            generada: "2026-11-14 10:00".into(),
            qr: Some(format!(
                "https://catalogo-vpfe.dian.gov.co/document/searchqr?documentkey={}",
                "a".repeat(96)
            )),
            pie: Some("Software DAD · Fabricante GISLA SAS NIT 901713998-3".into()),
        };

        let pdf = GeneradorTypst.tabla(&t).await.expect("compila");

        assert!(pdf.starts_with(b"%PDF-"));
        let sin_qr = GeneradorTypst
            .tabla(&TablaPdf { qr: None, ..t })
            .await
            .expect("compila");
        assert!(
            pdf.len() > sin_qr.len(),
            "el QR agrega contenido a cada página"
        );
    }
}
