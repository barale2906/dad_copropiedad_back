DROP TABLE IF EXISTS videos_reunion;
DELETE FROM archivos WHERE tipo_mime IN ('video/mp4', 'video/webm');
ALTER TABLE archivos DROP CONSTRAINT archivos_tipo_mime_check;
ALTER TABLE archivos ADD CONSTRAINT archivos_tipo_mime_check CHECK (tipo_mime IN (
    'application/pdf', 'image/jpeg', 'image/png', 'image/webp', 'image/heic', 'text/csv',
    'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet', 'application/xml'));
