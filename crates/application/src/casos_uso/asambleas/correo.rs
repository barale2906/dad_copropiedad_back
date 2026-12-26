//! Correos de la asamblea: el de la convocatoria y el de «registro aprobado», con **un solo
//! enlace** (un botón) cada uno. Quien los recibe sigue un enlace y ya: todo lo demás —confirmar
//! que la recibió, registrarse, entrar a votar y la videollamada— ocurre en esa página.
//!
//! El HTML va en tablas y con estilos en línea porque los clientes de correo no entienden otra
//! cosa. Todo texto que escriben las personas pasa por [`escapar`]. La versión en texto plano
//! lleva lo mismo.

use chrono::{DateTime, Datelike, Timelike, Utc};
use domain::{Modalidad, reserva::Tz};

use crate::puertos::asambleas::Reunion;

const DIAS: [&str; 7] = [
    "lunes",
    "martes",
    "miércoles",
    "jueves",
    "viernes",
    "sábado",
    "domingo",
];
const MESES: [&str; 12] = [
    "enero",
    "febrero",
    "marzo",
    "abril",
    "mayo",
    "junio",
    "julio",
    "agosto",
    "septiembre",
    "octubre",
    "noviembre",
    "diciembre",
];

/// `domingo 27 de diciembre de 2026, 7:00 a. m.`, en la hora de la copropiedad.
pub(super) fn fecha_larga(t: DateTime<Utc>, tz: Tz) -> String {
    let l = t.with_timezone(&tz);
    let (tarde, hora) = l.hour12();
    format!(
        "{} {} de {} de {}, {hora}:{:02} {}",
        DIAS[l.weekday().num_days_from_monday() as usize],
        l.day(),
        MESES[l.month0() as usize],
        l.year(),
        l.minute(),
        if tarde { "p. m." } else { "a. m." }
    )
}

/// Dónde es la reunión. En una mixta van las dos formas; el enlace de la videollamada nunca sale
/// en un mensaje: se entrega en la papeleta al registrar el ingreso, para que quien se conecta
/// cuente para el quórum.
pub(super) fn donde(r: &Reunion) -> String {
    let lugar = r.lugar.as_deref().unwrap_or("lugar por definir");
    match r.modalidad {
        Modalidad::Presencial => lugar.to_owned(),
        Modalidad::Virtual => "Por videollamada".to_owned(),
        Modalidad::Mixta => format!("{lugar} o por videollamada"),
        Modalidad::Escrita => "Consulta por escrito (sin reunión)".to_owned(),
    }
}

/// Lo que cambia de un correo de convocatoria a otro.
pub(super) struct DatosConvocatoria<'a> {
    pub copropiedad: &'a str,
    pub reunion: &'a Reunion,
    /// Nombre de quien la recibe.
    pub nombre: &'a str,
    pub fecha: &'a str,
    /// Hasta cuándo se responde (consulta por escrito).
    pub plazo: Option<&'a str>,
    /// Títulos del orden del día (art. 39).
    pub puntos: &'a [String],
    /// Código de cada bien y su código de registro. Vacío en una consulta por escrito.
    pub codigos: &'a [(String, String)],
    /// Enlace personal; `None` sin `WEB_URL_PUBLICA`.
    pub enlace: Option<&'a str>,
}

impl DatosConvocatoria<'_> {
    fn clase(&self) -> String {
        if self.reunion.modalidad == Modalidad::Escrita {
            "consulta por escrito".to_owned()
        } else {
            format!("asamblea general {}", self.reunion.tipo)
        }
    }

    /// Qué gana la persona con el botón, según la modalidad.
    fn invitacion(&self) -> &'static str {
        match self.reunion.modalidad {
            Modalidad::Presencial => {
                "Confirme que recibió esta convocatoria y adelante su registro: el día de la asamblea entrará sin filas."
            }
            Modalidad::Virtual => {
                "Confirme que recibió esta convocatoria y regístrese: por este mismo enlace entrará a la videollamada y votará."
            }
            Modalidad::Mixta => {
                "Confirme que recibió esta convocatoria, díganos si irá al salón o se conectará, y regístrese. Si se conecta, por este mismo enlace entrará a la videollamada y votará."
            }
            Modalidad::Escrita => "Confirme que recibió esta consulta.",
        }
    }

    fn boton(&self) -> &'static str {
        if self.codigos.is_empty() {
            "Confirmar que la recibí"
        } else {
            "Confirmar y registrarme"
        }
    }

    pub(super) fn texto(&self) -> String {
        let r = self.reunion;
        let mut t = format!(
            "{}\n\nHola, {}:\n\nSe convoca a la {} «{}» ({} convocatoria, modalidad {}).\n\nFecha: {}\nLugar: {}\n",
            self.copropiedad,
            self.nombre,
            self.clase(),
            r.titulo,
            r.convocatoria.as_str().replace('_', " "),
            r.modalidad,
            self.fecha,
            donde(r),
        );
        if let Some(plazo) = self.plazo {
            t.push_str(&format!("Plazo para responder: {plazo}\n"));
        }
        if let Some(enlace) = self.enlace {
            t.push_str(&format!(
                "\n{}\n\n{}:\n{enlace}\n\nEl enlace es personal: no lo comparta. Guárdelo, le sirve hasta el final de la asamblea.\n",
                self.invitacion(),
                self.boton()
            ));
        }
        if !self.puntos.is_empty() {
            t.push_str("\nOrden del día:\n");
            for (i, p) in self.puntos.iter().enumerate() {
                t.push_str(&format!("  {}. {p}\n", i + 1));
            }
        }
        if !self.codigos.is_empty() {
            t.push_str("\nSu código de registro, por si la mesa se lo pide (es personal):\n");
            for (bien, codigo) in self.codigos {
                t.push_str(&format!("  Inmueble {bien}: código {codigo}\n"));
            }
        }
        t.push_str(PODER);
        t.push('\n');
        t
    }

    pub(super) fn html(&self) -> String {
        let r = self.reunion;
        let mut filas = fila_dato("Fecha", self.fecha) + &fila_dato("Lugar", &donde(r));
        if let Some(plazo) = self.plazo {
            filas.push_str(&fila_dato("Plazo para responder", plazo));
        }
        let mut cuerpo = format!(
            r#"<p style="margin:0 0 6px;font-size:16px">Hola, {}:</p>
<p style="margin:0 0 18px;font-size:16px">Lo invitamos a la {} ({} convocatoria).</p>
<table role="presentation" width="100%" cellpadding="0" cellspacing="0" style="background:#eef6f7;border-radius:10px;margin:0 0 22px"><tr><td style="padding:16px 18px">{filas}</td></tr></table>"#,
            escapar(self.nombre),
            escapar(&self.clase()),
            escapar(&r.convocatoria.as_str().replace('_', " ")),
        );
        if let Some(enlace) = self.enlace {
            cuerpo.push_str(&format!(
                r#"<p style="margin:0 0 16px;font-size:16px;text-align:center">{}</p>{}
<p style="margin:0 0 24px;font-size:13px;color:#526570;text-align:center">El botón es personal: no lo comparta. Guarde este correo, le sirve hasta el final de la asamblea.</p>"#,
                escapar(self.invitacion()),
                boton(enlace, self.boton())
            ));
        }
        if !self.puntos.is_empty() {
            let puntos: String = self
                .puntos
                .iter()
                .map(|p| format!(r#"<li style="margin:0 0 6px">{}</li>"#, escapar(p)))
                .collect();
            cuerpo.push_str(&format!(
                r#"<h2 style="margin:0 0 8px;font-size:17px;color:#0b2a3c">Orden del día</h2>
<ol style="margin:0 0 22px;padding-left:22px;font-size:15px">{puntos}</ol>"#
            ));
        }
        if !self.codigos.is_empty() {
            let codigos: String = self
                .codigos
                .iter()
                .map(|(bien, codigo)| {
                    format!(
                        "<br>Inmueble {}: <strong>{}</strong>",
                        escapar(bien),
                        escapar(codigo)
                    )
                })
                .collect();
            cuerpo.push_str(&format!(
                r#"<p style="margin:0 0 14px;font-size:13px;color:#526570">Su código de registro, por si la mesa se lo pide (es personal):{codigos}</p>"#
            ));
        }
        cuerpo.push_str(&format!(
            r#"<p style="margin:0;font-size:13px;color:#526570">{}</p>"#,
            PODER.trim()
        ));
        marco(self.copropiedad, &r.titulo, &cuerpo)
    }
}

const PODER: &str =
    "\nSi no puede asistir, puede otorgar poder a otra persona (Ley 675 de 2001, art. 37).";

/// Texto y HTML de «su registro fue aprobado»: sale con el registro ya abierto.
pub(super) fn registro_aprobado(
    copropiedad: &str,
    r: &Reunion,
    codigo_bien: &str,
    enlace: &str,
) -> (String, String) {
    let texto = format!(
        "{copropiedad}\n\nLa mesa aprobó su registro para «{}» (inmueble {codigo_bien}).\n\nPara entrar a la asamblea y votar, abra esta página y escriba el inmueble y su código de registro:\n{enlace}\n",
        r.titulo
    );
    let cuerpo = format!(
        r#"<p style="margin:0 0 18px;font-size:16px">La mesa aprobó su registro (inmueble <strong>{}</strong>) y la asamblea ya está recibiendo asistentes.</p>
<p style="margin:0 0 16px;font-size:16px;text-align:center">Entre, escriba el inmueble y su código de registro, y registre su ingreso para contar en el quórum y votar.</p>{}"#,
        escapar(codigo_bien),
        boton(enlace, "Entrar a la asamblea")
    );
    (texto, marco(copropiedad, &r.titulo, &cuerpo))
}

fn fila_dato(rotulo: &str, valor: &str) -> String {
    format!(
        r#"<p style="margin:0 0 8px;font-size:16px"><span style="font-size:13px;color:#526570">{}</span><br><strong>{}</strong></p>"#,
        escapar(rotulo),
        escapar(valor)
    )
}

fn boton(enlace: &str, texto: &str) -> String {
    format!(
        r#"<table role="presentation" align="center" cellpadding="0" cellspacing="0" style="margin:0 auto 12px"><tr><td style="background:#0b7a75;border-radius:8px"><a href="{}" style="display:inline-block;padding:16px 30px;font-size:18px;font-weight:bold;color:#ffffff;text-decoration:none">{}</a></td></tr></table>"#,
        escapar(enlace),
        escapar(texto)
    )
}

fn marco(copropiedad: &str, titulo: &str, cuerpo: &str) -> String {
    format!(
        r#"<!DOCTYPE html>
<html lang="es"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"></head>
<body style="margin:0;padding:0;background:#e6ecef;font-family:Arial,Helvetica,sans-serif;color:#1c2b33;line-height:1.45">
<table role="presentation" width="100%" cellpadding="0" cellspacing="0"><tr><td align="center" style="padding:20px 10px">
<table role="presentation" width="100%" cellpadding="0" cellspacing="0" style="max-width:600px;background:#ffffff;border-radius:12px;overflow:hidden">
<tr><td style="background:#0b2a3c;padding:26px 24px;color:#ffffff"><p style="margin:0 0 6px;font-size:14px;color:#a9d8d6">{}</p><h1 style="margin:0;font-size:25px;line-height:1.25;color:#ffffff">{}</h1></td></tr>
<tr><td style="padding:24px">{cuerpo}</td></tr>
</table></td></tr></table></body></html>"#,
        escapar(copropiedad),
        escapar(titulo)
    )
}

/// Escapa un texto para ponerlo en el HTML (contenido o atributo entre comillas dobles).
fn escapar(t: &str) -> String {
    let mut s = String::with_capacity(t.len());
    for c in t.chars() {
        match c {
            '&' => s.push_str("&amp;"),
            '<' => s.push_str("&lt;"),
            '>' => s.push_str("&gt;"),
            '"' => s.push_str("&quot;"),
            '\'' => s.push_str("&#39;"),
            _ => s.push(c),
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    #[test]
    fn la_fecha_va_en_palabras_y_en_la_hora_de_la_copropiedad() {
        let t = |h, m| Utc.with_ymd_and_hms(2026, 12, 27, h, m, 0).unwrap();
        assert_eq!(
            fecha_larga(t(12, 0), Tz::bogota()),
            "domingo 27 de diciembre de 2026, 7:00 a. m."
        );
        assert_eq!(
            fecha_larga(t(17, 5), Tz::bogota()),
            "domingo 27 de diciembre de 2026, 12:05 p. m."
        );
    }

    #[test]
    fn lo_que_escriben_las_personas_no_entra_como_html() {
        let html = marco("PH <b>", "\"Título\" & más", "");
        assert!(html.contains("PH &lt;b&gt;"));
        assert!(html.contains("&quot;Título&quot; &amp; más"));
    }
}
