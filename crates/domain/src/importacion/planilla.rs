//! Lectura común de las planillas del censo: encabezados, filas con datos y celdas, incluidas
//! las que dicen a qué bien privado va cada fila.

use super::{ErrorFila, destino::DestinoFila, normalizar_encabezado};
use crate::{
    Documento,
    bien_privado::{CodigoAgrupacion, CodigoBienPrivado, NumeroBienPrivado},
};

/// Filas de datos máximas de una planilla del censo, de mascotas o de vehículos.
pub const MAXIMO_FILAS_CENSO: usize = 5_000;

pub(super) const CODIGO: &str = "codigo";
pub(super) const AGRUPACION: &str = "agrupacion";
pub(super) const NUMERO: &str = "numero";

/// Resultado de leer una planilla: las filas válidas y los errores por fila.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanillaLeida<F> {
    pub filas: Vec<F>,
    pub errores: Vec<ErrorFila>,
    /// Filas de datos no vacías.
    pub total_filas: u32,
}

/// Celdas de una fila, por nombre de columna, con los errores que se van encontrando.
pub(super) struct Celdas<'a> {
    pub fila: u32,
    celdas: &'a [String],
    columnas: &'a [(&'static str, usize)],
    errores: Vec<ErrorFila>,
}

impl<'a> Celdas<'a> {
    pub fn celda(&self, columna: &str) -> Option<&'a str> {
        self.columnas
            .iter()
            .find(|(c, _)| *c == columna)
            .and_then(|(_, i)| self.celdas.get(*i))
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
    }

    pub fn error(&mut self, columna: &str, mensaje: &str) {
        self.errores
            .push(ErrorFila::new(self.fila, Some(columna), mensaje));
    }

    pub fn sin_errores(&self) -> bool {
        self.errores.is_empty()
    }

    /// Celda convertida; una celda inválida registra el error y queda en `None`.
    pub fn convertir<T>(
        &mut self,
        columna: &str,
        mensaje: &str,
        f: impl FnOnce(&str) -> Option<T>,
    ) -> Option<T> {
        let valor = self.celda(columna)?;
        let convertido = f(valor);
        if convertido.is_none() {
            self.error(columna, mensaje);
        }
        convertido
    }

    /// `si` o `no`; vacío es `no`.
    pub fn si_o_no(&mut self, columna: &str) -> bool {
        si_o_no(self.celda(columna)).unwrap_or_else(|| {
            self.error(columna, "escriba `si` o `no`");
            false
        })
    }

    pub fn documento(&mut self, columna: &str) -> Option<Documento> {
        self.convertir(columna, "de 3 a 20 letras o dígitos, sin puntos", |v| {
            Documento::new(v).ok()
        })
    }

    /// Bien al que va la fila: exige `codigo` o `numero`.
    pub fn destino(&mut self) -> DestinoFila {
        if self.celda(CODIGO).is_none() && self.celda(NUMERO).is_none() {
            self.error(CODIGO, "falta el código (o el número) del bien privado");
        }
        DestinoFila {
            codigo: self.convertir(CODIGO, "de 1 a 40 caracteres", |v| {
                CodigoBienPrivado::new(v).ok()
            }),
            agrupacion: self.convertir(AGRUPACION, "de 1 a 10 letras o dígitos, p. ej. T3", |v| {
                CodigoAgrupacion::new(v).ok()
            }),
            numero: self.convertir(NUMERO, "de 1 a 20 letras, dígitos o guiones", |v| {
                NumeroBienPrivado::new(v).ok()
            }),
        }
    }
}

/// `si`, `s`, `x`, `1` o `verdadero` = sí; vacío, `no`, `n`, `0` o `falso` = no.
pub(super) fn si_o_no(celda: Option<&str>) -> Option<bool> {
    match celda.map(normalizar_encabezado).as_deref() {
        None | Some("no" | "n" | "0" | "falso") => Some(false),
        Some("si" | "s" | "x" | "1" | "verdadero") => Some(true),
        Some(_) => None,
    }
}

fn encabezados(
    fila: &[String],
    conocidas: &[&'static str],
    exigidas: &[&[&str]],
) -> Result<Vec<(&'static str, usize)>, Vec<ErrorFila>> {
    let mut columnas: Vec<(&'static str, usize)> = Vec::new();
    let mut errores = Vec::new();
    for (i, celda) in fila.iter().enumerate() {
        let nombre = normalizar_encabezado(celda);
        if let Some(c) = conocidas.iter().find(|c| **c == nombre) {
            if columnas.iter().any(|(x, _)| x == c) {
                errores.push(ErrorFila::new(1, Some(c), "columna repetida"));
            } else {
                columnas.push((c, i));
            }
        }
    }
    let tiene = |c: &str| columnas.iter().any(|(x, _)| *x == c);
    for grupo in [&[CODIGO, NUMERO][..]].iter().chain(exigidas) {
        if grupo.iter().any(|c| tiene(c)) {
            continue;
        }
        errores.push(match grupo {
            [unica] => ErrorFila::new(1, Some(unica), "falta la columna obligatoria"),
            varias => ErrorFila::new(
                1,
                None,
                format!(
                    "la planilla debe tener la columna `{}`",
                    varias.join("` o la columna `")
                ),
            ),
        });
    }
    if errores.is_empty() {
        Ok(columnas)
    } else {
        Err(errores)
    }
}

/// Lee una planilla (la primera fila son los encabezados, sin importar mayúsculas ni tildes;
/// las columnas desconocidas se ignoran) y convierte cada fila con `leer_fila`. Además de
/// `codigo` o `numero`, exige al menos una columna de cada grupo de `exigidas`.
pub(super) fn leer<F>(
    filas: &[Vec<String>],
    conocidas: &[&'static str],
    exigidas: &[&[&str]],
    mut leer_fila: impl FnMut(&mut Celdas<'_>) -> Option<F>,
) -> PlanillaLeida<F> {
    let mut p = PlanillaLeida {
        filas: Vec::new(),
        errores: Vec::new(),
        total_filas: 0,
    };
    let Some((encabezado, datos)) = filas.split_first() else {
        p.errores
            .push(ErrorFila::new(1, None, "la planilla está vacía"));
        return p;
    };
    let columnas = match encabezados(encabezado, conocidas, exigidas) {
        Ok(c) => c,
        Err(errores) => {
            p.errores = errores;
            return p;
        }
    };
    let datos: Vec<(u32, &Vec<String>)> = datos
        .iter()
        .enumerate()
        .filter(|(_, f)| f.iter().any(|c| !c.trim().is_empty()))
        .map(|(i, f)| (u32::try_from(i + 2).unwrap_or(u32::MAX), f))
        .collect();
    p.total_filas = u32::try_from(datos.len()).unwrap_or(u32::MAX);
    if datos.len() > MAXIMO_FILAS_CENSO {
        p.errores.push(ErrorFila::new(
            1,
            None,
            format!("máximo {MAXIMO_FILAS_CENSO} filas por archivo"),
        ));
        return p;
    }
    for (fila, celdas) in datos {
        let mut c = Celdas {
            fila,
            celdas,
            columnas: &columnas,
            errores: Vec::new(),
        };
        match leer_fila(&mut c) {
            Some(f) if c.sin_errores() => p.filas.push(f),
            _ => p.errores.append(&mut c.errores),
        }
    }
    p
}
