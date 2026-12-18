-- Canonical die-cut A4 3 x 7 preset. Promote the unchanged trial in place
-- to preserve its ID and all label-list references; retain customized variants.
UPDATE label_preset SET user_id=NULL,is_system=TRUE,show_borders=FALSE,updated_at=CURRENT_TIMESTAMP
WHERE id=(
  SELECT MIN(id) FROM label_preset
  WHERE title='Этикетка 70х42.4мм' AND NOT is_system AND deleted_at IS NULL
    AND page_width=210 AND page_height=297 AND cell_width=70 AND ABS(cell_height-42.4)<0.0001
    AND ABS(page_margin_top-0.1)<0.0001 AND ABS(page_margin_bottom-0.1)<0.0001
    AND page_margin_left=0 AND page_margin_right=0
    AND cell_pad_top=6 AND cell_pad_right=6 AND cell_pad_bottom=6 AND cell_pad_left=6
    AND barcode_position='left' AND barcode_text_gap=3 AND barcode_size=18 AND show_text
    AND font_id=(SELECT id FROM font WHERE key='robotocondensedb')
    AND font_size_min=7 AND font_size_max=18 AND font_size_step=0.5 AND ABS(line_height_factor-1.2)<0.0001
) AND NOT EXISTS(SELECT 1 FROM label_preset WHERE title='Этикетка 70х42.4мм' AND is_system);
INSERT INTO label_preset(user_id,title,is_system,page_width,page_height,page_margin_top,page_margin_right,page_margin_bottom,page_margin_left,cell_width,cell_height,cell_pad_top,cell_pad_right,cell_pad_bottom,cell_pad_left,barcode_position,barcode_text_gap,barcode_size,show_text,font_id,font_size_min,font_size_max,font_size_step,line_height_factor,show_borders,created_at,updated_at)
SELECT NULL,'Этикетка 70х42.4мм',TRUE,210,297,0.1,0,0.1,0,70,42.4,6,6,6,6,'left',3,18,TRUE,(SELECT id FROM font WHERE key='robotocondensedb'),7,18,0.5,1.2,FALSE,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP
WHERE NOT EXISTS(SELECT 1 FROM label_preset WHERE title='Этикетка 70х42.4мм' AND is_system);
