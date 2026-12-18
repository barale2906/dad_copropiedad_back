-- Videos internos de la proyección de una asamblea (plan de asambleas remotas, etapa 4).
--
-- Se reproducen en bucle en la pantalla de la sala mientras la gente se registra. Son cortos y
-- propios: un archivo guardado en el servidor (MP4 o WebM) o una URL definida por la entidad
-- (p. ej. de su propio servidor); nunca un servicio de terceros incrustado.
ALTER TABLE archivos DROP CONSTRAINT archivos_tipo_mime_check;
ALTER TABLE archivos ADD CONSTRAINT archivos_tipo_mime_check CHECK (tipo_mime IN (
    'application/pdf', 'image/jpeg', 'image/png', 'image/webp', 'image/heic', 'text/csv',
    'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet', 'application/xml',
    'video/mp4', 'video/webm'));

CREATE TABLE videos_reunion (
    id          UUID        PRIMARY KEY,
    tenant_id   UUID        NOT NULL REFERENCES copropiedades (id),
    reunion_id  UUID        NOT NULL,
    orden       SMALLINT    NOT NULL CHECK (orden > 0),
    titulo      TEXT        NOT NULL CHECK (char_length(titulo) BETWEEN 1 AND 200),
    -- Un archivo del servidor …
    archivo_id  UUID,
    -- … o una URL definida (http o https).
    url         TEXT        CHECK (char_length(url) <= 500 AND url ~ '^https?://[^[:space:]]+$'),
    creado_por  UUID,
    creado_en   TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK ((archivo_id IS NULL) <> (url IS NULL)),
    UNIQUE (tenant_id, id),
    UNIQUE (reunion_id, orden),
    FOREIGN KEY (tenant_id, reunion_id) REFERENCES reuniones (tenant_id, id),
    FOREIGN KEY (tenant_id, archivo_id) REFERENCES archivos (tenant_id, id)
);
CREATE INDEX ix_videos_reunion ON videos_reunion (reunion_id);

ALTER TABLE videos_reunion ENABLE ROW LEVEL SECURITY;
CREATE POLICY aislamiento_tenant ON videos_reunion
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, DELETE ON videos_reunion TO dad_app;
