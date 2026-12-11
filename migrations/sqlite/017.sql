-- Восстановление стандартных пользовательских шаблонов этикеток «Лоток 1л» и «Хранилища».
-- Значения взяты из prod-базы b220.ru (снимок data/flux-backup, 2026-09) и с тех пор не менялись.
-- Каждый живой пользователь, у которого ещё нет такого шаблона, получает свою копию
-- (is_system=0, как в prod); повторное выполнение миграции ничего не меняет.
INSERT INTO label_preset(user_id,title,is_system,page_width,page_height,page_margin_top,page_margin_right,page_margin_bottom,page_margin_left,cell_width,cell_height,cell_pad_top,cell_pad_right,cell_pad_bottom,cell_pad_left,barcode_position,barcode_text_gap,barcode_size,show_text,font_id,font_size_min,font_size_max,font_size_step,line_height_factor,created_at,updated_at)
SELECT u.id,'Лоток 1л',0,210,297,10,10,10,10,77,22,3,6,5,6,'left',2,13,1,(SELECT id FROM font WHERE key='dejavusanscondensedb'),5,24,0.5,1.25,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP
FROM "user" u
WHERE u.deleted_at IS NULL
  AND NOT EXISTS (SELECT 1 FROM label_preset p WHERE p.user_id=u.id AND p.title='Лоток 1л' AND p.deleted_at IS NULL);
INSERT INTO label_preset(user_id,title,is_system,page_width,page_height,page_margin_top,page_margin_right,page_margin_bottom,page_margin_left,cell_width,cell_height,cell_pad_top,cell_pad_right,cell_pad_bottom,cell_pad_left,barcode_position,barcode_text_gap,barcode_size,show_text,font_id,font_size_min,font_size_max,font_size_step,line_height_factor,created_at,updated_at)
SELECT u.id,'Хранилища',0,210,297,10,10,10,10,95,20,2,2,2,2,'left',2,13,1,(SELECT id FROM font WHERE key='dejavusanscondensedb'),5,24,0.5,1.25,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP
FROM "user" u
WHERE u.deleted_at IS NULL
  AND NOT EXISTS (SELECT 1 FROM label_preset p WHERE p.user_id=u.id AND p.title='Хранилища' AND p.deleted_at IS NULL);
