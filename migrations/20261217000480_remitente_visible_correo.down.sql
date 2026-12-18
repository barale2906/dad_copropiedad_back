DROP FUNCTION outbox_reclamar(TEXT[], INTEGER);
CREATE FUNCTION outbox_reclamar(p_canales TEXT[], p_limite INTEGER)
RETURNS TABLE (id BIGINT, tenant_id UUID, canal TEXT, prioridad SMALLINT, linea TEXT,
               destino TEXT, payload JSONB, intentos INTEGER)
LANGUAGE sql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT o.id, o.tenant_id, o.canal, o.prioridad, o.linea, o.destino, o.payload, o.intentos
    FROM outbox o
    WHERE o.estado = 'pendiente'
      AND o.disponible_en <= now()
      AND o.canal = ANY (p_canales)
    ORDER BY o.prioridad, o.disponible_en, o.id
    LIMIT p_limite
    FOR UPDATE SKIP LOCKED
$$;

REVOKE ALL ON FUNCTION outbox_reclamar(TEXT[], INTEGER) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION outbox_reclamar(TEXT[], INTEGER) TO dad_app;
