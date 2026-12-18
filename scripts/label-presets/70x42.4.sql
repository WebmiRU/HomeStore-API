-- HomeStore: ручная установка ТЕСТОВОГО пользовательского шаблона.
-- SQLite и PostgreSQL. Не является штатной миграцией, не меняет версию БД.
-- Владелец: ID 1 (обычная однопользовательская установка).
-- При повторном запуске не перезаписывает настройки/изменения пользователя.
BEGIN;
INSERT INTO label_preset (
    user_id, title, is_system,
    page_width, page_height,
    page_margin_top, page_margin_right, page_margin_bottom, page_margin_left,
    cell_width, cell_height,
    cell_pad_top, cell_pad_right, cell_pad_bottom, cell_pad_left,
    barcode_position, barcode_text_gap, barcode_size, show_text,
    font_id, font_size_min, font_size_max, font_size_step, line_height_factor,
    created_at, updated_at
)
SELECT u.id, 'Этикетка 70х42.4мм', false,
    210, 297,
    0.1, 0, 0.1, 0,
    70, 42.4,
    6, 6, 6, 6,
    'left', 3, 18, true,
    f.id, 7, 18, 0.5, 1.2,
    CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
FROM "user" AS u
JOIN font AS f ON f.key = 'robotocondensedb'
WHERE u.id = 1 AND u.deleted_at IS NULL
  AND NOT EXISTS (
      SELECT 1 FROM label_preset AS p
      WHERE p.title = 'Этикетка 70х42.4мм'
        AND p.deleted_at IS NULL AND (p.user_id = u.id OR p.is_system)
  );
COMMIT;
