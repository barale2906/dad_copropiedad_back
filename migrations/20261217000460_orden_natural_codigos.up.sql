-- Orden natural de los códigos (de bienes privados y similares): «T1-1101» … «T1-1908» antes de
-- «T1-11001», y las letras antes que los números (A, B, C … 1, 2, 3 …).
--
-- Cada tramo de dígitos se rellena con ceros a la izquierda y se marca con `~` (mayor que
-- cualquier letra en el orden de bytes), así que comparar la clave byte a byte da el orden
-- humano sin depender de la collation de la base. Se devuelve `bytea` por lo mismo.
CREATE FUNCTION clave_natural(texto TEXT)
RETURNS BYTEA
LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE
AS $$
    SELECT convert_to(
        coalesce(string_agg(
            CASE WHEN r.m[1] ~ '^[0-9]'
                 THEN '~' || lpad(ltrim(r.m[1], '0'), 20, '0')
                 ELSE r.m[1]
            END, '' ORDER BY r.n), ''),
        'UTF8')
    FROM regexp_matches(public.normalizar(texto), '([0-9]+|[^0-9]+)', 'g')
         WITH ORDINALITY AS r(m, n)
$$;

-- Listado de bienes privados paginado por este orden.
CREATE INDEX ix_bienes_privados_orden_natural
    ON bienes_privados (tenant_id, public.clave_natural(codigo), id);
