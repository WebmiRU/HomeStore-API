INSERT INTO font(name,key)
SELECT 'PT Sans Narrow Bold','ptsansnarrowb'
WHERE NOT EXISTS (SELECT 1 FROM font WHERE key='ptsansnarrowb' OR name='PT Sans Narrow Bold');
