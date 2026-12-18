ALTER TABLE label_preset ADD COLUMN show_borders BOOLEAN NOT NULL DEFAULT TRUE CHECK(show_borders IN (0,1));
UPDATE label_preset SET show_borders=FALSE WHERE title='Этикетка 70х42.4мм' AND ABS(cell_width-70)<0.0001 AND ABS(cell_height-42.4)<0.0001 AND ABS(page_width-210)<0.0001 AND ABS(page_height-297)<0.0001;
