-- El correo sale siempre desde la dirección autenticada de la plataforma (SPF/DKIM/DMARC), pero
-- quien lo recibe ve el nombre de la entidad dueña del mensaje y, al responder, escribe al
-- correo de contacto de esa entidad. `outbox_reclamar` entrega ambos datos junto al mensaje
-- (la entidad de la plataforma y los mensajes sin entidad salen con el nombre por defecto).
DROP FUNCTION outbox_reclamar(TEXT[], INTEGER);
CREATE FUNCTION outbox_reclamar(p_canales TEXT[], p_limite INTEGER)
RETURNS TABLE (id BIGINT, tenant_id UUID, canal TEXT, prioridad SMALLINT, linea TEXT,
               destino TEXT, payload JSONB, intentos INTEGER,
               remitente_nombre TEXT, responder_a TEXT)
LANGUAGE sql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT o.id, o.tenant_id, o.canal, o.prioridad, o.linea, o.destino, o.payload, o.intentos,
           CASE WHEN e.es_plataforma THEN NULL ELSE e.nombre END,
           CASE WHEN e.es_plataforma THEN NULL ELSE e.correo END
    FROM outbox o
    LEFT JOIN entidades e ON e.id = o.tenant_id
    WHERE o.estado = 'pendiente'
      AND o.disponible_en <= now()
      AND o.canal = ANY (p_canales)
    ORDER BY o.prioridad, o.disponible_en, o.id
    LIMIT p_limite
    FOR UPDATE OF o SKIP LOCKED
$$;

REVOKE ALL ON FUNCTION outbox_reclamar(TEXT[], INTEGER) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION outbox_reclamar(TEXT[], INTEGER) TO dad_app;
