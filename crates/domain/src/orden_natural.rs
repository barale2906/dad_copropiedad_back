//! Orden natural de códigos («T1-1101», «T1-11001», «A-3»): los tramos numéricos se comparan
//! como números y las letras van antes que los números (A, B, C … 1, 2, 3 …).
//!
//! Es la misma regla de la función SQL `clave_natural`: un listado ordenado en la base y uno
//! ordenado aquí (dobles en memoria, hojas generadas en código) salen en el mismo orden.

use std::cmp::Ordering;

/// Dígitos con que se rellena cada tramo numérico (igual que `lpad(…, 20, '0')` en SQL).
const ANCHO_NUMERO: usize = 20;

/// Clave de ordenamiento de `codigo`: comparar dos claves byte a byte da el orden natural.
///
/// Se ignoran mayúsculas y minúsculas. Cada tramo de dígitos se rellena con ceros a la
/// izquierda y se marca con `~`, que en bytes es mayor que cualquier letra.
pub fn clave_natural(codigo: &str) -> Vec<u8> {
    let mut clave = String::with_capacity(codigo.len() + ANCHO_NUMERO);
    let mut digitos = String::new();
    let cerrar = |clave: &mut String, digitos: &mut String| {
        if !digitos.is_empty() {
            let sin_ceros = digitos.trim_start_matches('0');
            clave.push('~');
            clave.push_str(&format!("{sin_ceros:0>ANCHO_NUMERO$}"));
            digitos.clear();
        }
    };
    for c in codigo.chars() {
        if c.is_ascii_digit() {
            digitos.push(c);
        } else {
            cerrar(&mut clave, &mut digitos);
            clave.extend(c.to_lowercase());
        }
    }
    cerrar(&mut clave, &mut digitos);
    clave.into_bytes()
}

/// Compara dos códigos con el orden natural.
pub fn comparar_codigos(a: &str, b: &str) -> Ordering {
    clave_natural(a).cmp(&clave_natural(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ordenar(mut v: Vec<&str>) -> Vec<&str> {
        v.sort_by(|a, b| comparar_codigos(a, b));
        v
    }

    #[test]
    fn los_pisos_siguen_el_orden_numerico_y_no_el_del_texto() {
        assert_eq!(
            ordenar(vec![
                "T1-11001", "T1-1201", "T1-1101", "T1-1908", "T1-11708", "T1-1102"
            ]),
            vec![
                "T1-1101", "T1-1102", "T1-1201", "T1-1908", "T1-11001", "T1-11708"
            ]
        );
    }

    #[test]
    fn las_letras_van_antes_que_los_numeros() {
        assert_eq!(
            ordenar(vec!["T1-2", "T1-B", "T1-10", "T1-A", "T1-1"]),
            vec!["T1-A", "T1-B", "T1-1", "T1-2", "T1-10"]
        );
        assert_eq!(ordenar(vec!["T1-1", "T1-A1"]), vec!["T1-A1", "T1-1"]);
    }

    #[test]
    fn la_torre_se_ordena_antes_que_el_apartamento() {
        assert_eq!(
            ordenar(vec!["T10-101", "T2-101", "T1-999", "T2-99"]),
            vec!["T1-999", "T2-99", "T2-101", "T10-101"]
        );
    }

    #[test]
    fn ignora_mayusculas_y_los_ceros_a_la_izquierda_desempatan_por_igual() {
        assert_eq!(comparar_codigos("t1-a", "T1-A"), Ordering::Equal);
        assert_eq!(comparar_codigos("T1-007", "T1-7"), Ordering::Equal);
        assert_eq!(comparar_codigos("T1-007", "T1-8"), Ordering::Less);
    }
}
