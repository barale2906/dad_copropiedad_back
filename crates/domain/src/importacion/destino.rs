//! A qué bien privado va cada fila de una planilla (censo, mascotas y vehículos).
//!
//! La regla busca siempre en lo **registrado** y nunca arma un código con la nomenclatura:
//!
//! - Con `codigo`: el bien que lo tiene (primero exacto; si no, sin distinguir mayúsculas). Si
//!   la fila trae además `agrupacion` o `numero`, deben ser los de ese mismo bien.
//! - Sin `codigo`: el bien con ese `numero` en esa `agrupacion`; sin `agrupacion`, solo se busca
//!   entre los bienes que no tienen.
//!
//! Si no hay exactamente un bien, la fila es un error: no se adivina.

use std::collections::BTreeMap;

use crate::{
    BienPrivadoId,
    bien_privado::{CodigoAgrupacion, CodigoBienPrivado, NumeroBienPrivado},
};

/// Lo que una fila dice sobre su bien privado.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DestinoFila {
    pub codigo: Option<CodigoBienPrivado>,
    pub agrupacion: Option<CodigoAgrupacion>,
    pub numero: Option<NumeroBienPrivado>,
}

/// Bien privado activo, tal como está registrado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BienRegistrado {
    pub id: BienPrivadoId,
    pub codigo: CodigoBienPrivado,
    /// Código de su agrupación directa.
    pub agrupacion: Option<CodigoAgrupacion>,
    pub numero: Option<NumeroBienPrivado>,
}

/// Por qué no se encontró el bien de una fila.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ErrorDestino {
    /// Columna a la que se atribuye.
    pub columna: &'static str,
    pub mensaje: &'static str,
}

const fn error(columna: &'static str, mensaje: &'static str) -> ErrorDestino {
    ErrorDestino { columna, mensaje }
}

/// Bienes privados activos de una copropiedad, listos para ubicar filas.
#[derive(Debug, Clone, Default)]
pub struct IndiceBienes {
    bienes: Vec<BienRegistrado>,
    por_codigo: BTreeMap<String, Vec<usize>>,
    por_numero: BTreeMap<String, Vec<usize>>,
}

impl IndiceBienes {
    /// Indexa los bienes activos.
    pub fn new(bienes: Vec<BienRegistrado>) -> Self {
        let mut indice = Self::default();
        for (i, b) in bienes.iter().enumerate() {
            indice
                .por_codigo
                .entry(b.codigo.as_str().to_lowercase())
                .or_default()
                .push(i);
            if let Some(n) = &b.numero {
                indice
                    .por_numero
                    .entry(n.as_str().to_owned())
                    .or_default()
                    .push(i);
            }
        }
        indice.bienes = bienes;
        indice
    }

    fn candidatos<'a>(
        &'a self,
        mapa: &'a BTreeMap<String, Vec<usize>>,
        clave: &str,
    ) -> impl Iterator<Item = &'a BienRegistrado> {
        mapa.get(clave)
            .into_iter()
            .flatten()
            .filter_map(|i| self.bienes.get(*i))
    }

    /// El único bien al que se refiere la fila.
    ///
    /// # Errors
    ///
    /// [`ErrorDestino`] si no existe, hay varios o los datos de la fila se contradicen.
    pub fn localizar(&self, destino: &DestinoFila) -> Result<&BienRegistrado, ErrorDestino> {
        match &destino.codigo {
            Some(codigo) => self.por_codigo_escrito(codigo, destino),
            None => self.por_agrupacion_y_numero(destino),
        }
    }

    fn por_codigo_escrito(
        &self,
        codigo: &CodigoBienPrivado,
        destino: &DestinoFila,
    ) -> Result<&BienRegistrado, ErrorDestino> {
        let clave = codigo.as_str().to_lowercase();
        let todos: Vec<&BienRegistrado> = self.candidatos(&self.por_codigo, &clave).collect();
        let bien = match (todos.iter().find(|b| b.codigo == *codigo), todos.as_slice()) {
            (Some(exacto), _) => *exacto,
            (None, [unico]) => *unico,
            (None, []) => {
                return Err(error(
                    "codigo",
                    "no existe un bien privado activo con ese código",
                ));
            }
            (None, _) => {
                return Err(error(
                    "codigo",
                    "hay varios bienes con ese código; escríbalo con las mismas mayúsculas",
                ));
            }
        };
        if destino.agrupacion.is_some() && destino.agrupacion != bien.agrupacion {
            return Err(error(
                "agrupacion",
                "no es la agrupación del bien de ese código",
            ));
        }
        if destino.numero.is_some() && destino.numero != bien.numero {
            return Err(error("numero", "no es el número del bien de ese código"));
        }
        Ok(bien)
    }

    fn por_agrupacion_y_numero(
        &self,
        destino: &DestinoFila,
    ) -> Result<&BienRegistrado, ErrorDestino> {
        let Some(numero) = &destino.numero else {
            return Err(error(
                "codigo",
                "falta el código (o el número) del bien privado",
            ));
        };
        let mut iguales = self
            .candidatos(&self.por_numero, numero.as_str())
            .filter(|b| b.agrupacion == destino.agrupacion);
        match (iguales.next(), iguales.next()) {
            (Some(bien), None) => Ok(bien),
            (None, _) if destino.agrupacion.is_none() => Err(error(
                "numero",
                "no hay un bien sin agrupación con ese número: indique la agrupación o el código",
            )),
            (None, _) => Err(error(
                "numero",
                "no existe un bien privado activo con ese número en esa agrupación",
            )),
            _ => Err(error(
                "numero",
                "hay varios bienes con ese número y agrupación; use el código",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bien(codigo: &str, agrupacion: Option<&str>, numero: &str) -> BienRegistrado {
        BienRegistrado {
            id: BienPrivadoId::nuevo(),
            codigo: CodigoBienPrivado::new(codigo).expect("válido"),
            agrupacion: agrupacion.map(|a| CodigoAgrupacion::new(a).expect("válido")),
            numero: Some(NumeroBienPrivado::new(numero).expect("válido")),
        }
    }

    fn destino(codigo: &str, agrupacion: &str, numero: &str) -> DestinoFila {
        DestinoFila {
            codigo: (!codigo.is_empty()).then(|| CodigoBienPrivado::new(codigo).expect("válido")),
            agrupacion: (!agrupacion.is_empty())
                .then(|| CodigoAgrupacion::new(agrupacion).expect("válido")),
            numero: (!numero.is_empty()).then(|| NumeroBienPrivado::new(numero).expect("válido")),
        }
    }

    /// El bien `T1-101` tiene un código propio que no sigue la nomenclatura.
    fn indice() -> IndiceBienes {
        IndiceBienes::new(vec![
            bien("Apto Ana", Some("T1"), "101"),
            bien("T2-101", Some("T2"), "101"),
            bien("Local", None, "1"),
        ])
    }

    fn codigo(d: &DestinoFila) -> Result<String, &'static str> {
        indice()
            .localizar(d)
            .map(|b| b.codigo.as_str().to_owned())
            .map_err(|e| e.columna)
    }

    #[test]
    fn el_codigo_no_distingue_mayusculas() {
        assert_eq!(codigo(&destino("apto ana", "", "")), Ok("Apto Ana".into()));
        assert_eq!(codigo(&destino("T9-999", "", "")), Err("codigo"));
    }

    #[test]
    fn agrupacion_y_numero_se_buscan_en_lo_registrado() {
        assert_eq!(codigo(&destino("", "T1", "101")), Ok("Apto Ana".into()));
        assert_eq!(codigo(&destino("", "", "1")), Ok("Local".into()));
        // Sin agrupación no se adivina entre las torres.
        assert_eq!(codigo(&destino("", "", "101")), Err("numero"));
        assert_eq!(codigo(&destino("", "T3", "101")), Err("numero"));
    }

    #[test]
    fn una_fila_contradictoria_no_entra_en_ningun_bien() {
        assert_eq!(codigo(&destino("T2-101", "T1", "")), Err("agrupacion"));
        assert_eq!(codigo(&destino("T2-101", "T2", "102")), Err("numero"));
        assert_eq!(codigo(&destino("T2-101", "T2", "101")), Ok("T2-101".into()));
    }

    #[test]
    fn codigos_que_solo_difieren_en_mayusculas_exigen_el_exacto() {
        let i = IndiceBienes::new(vec![bien("Casa 1", None, "1"), bien("casa 1", None, "2")]);
        let exacto = i.localizar(&destino("casa 1", "", "")).expect("exacto");
        assert_eq!(exacto.codigo.as_str(), "casa 1");
        assert_eq!(
            i.localizar(&destino("CASA 1", "", ""))
                .map_err(|e| e.columna),
            Err("codigo")
        );
    }
}
