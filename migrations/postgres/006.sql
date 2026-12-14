ALTER TABLE public.inventory ADD COLUMN deleted_at TIMESTAMP;
CREATE INDEX inventory_trash_idx ON public.inventory(user_id,deleted_at);
