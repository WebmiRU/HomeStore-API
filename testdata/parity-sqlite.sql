-- Run only against a fresh database initialized with -init-sqlite.
BEGIN;
INSERT INTO "user" (id,name,email,password) VALUES
(1,'Fixture A','a@example.test','$2y$04$R7tl8Bm0T7a9qz18QX3OWOXFrM1bR37SAF2pAmL4ZZSksFrk.Tfk2'),
(2,'Fixture B','b@example.test','$2y$04$R7tl8Bm0T7a9qz18QX3OWOXFrM1bR37SAF2pAmL4ZZSksFrk.Tfk2');
INSERT INTO user_token (id,user_id,token) VALUES (1,1,'parity-owner-a'),(2,2,'parity-owner-b');
INSERT INTO unit (id,user_id,title_short,title_full,created_at,updated_at,deleted_at) VALUES
(1,1,'кг','килограмм','2026-01-01 12:00:00','2026-01-02 12:00:00',NULL),
(2,2,'м','метр','2026-01-01 12:00:00','2026-01-02 12:00:00',NULL),
(3,1,'шт','штука',NULL,NULL,'2026-01-03 12:00:00'),
(4,1,'л','литр',NULL,NULL,NULL);
INSERT INTO property (id,user_id,unit_id,deleted_at,title,type) VALUES
(1,1,1,NULL,'Fixture mass','float'),(2,2,1,NULL,'Fixture other','float'),(3,1,1,'2026-01-03 12:00:00','Fixture deleted','float');
INSERT INTO category(id,user_id,title,parent_id) VALUES(10,1,'Fixture root',NULL),(11,1,'Fixture child',10);
INSERT INTO item(id,user_id,title,category_id) VALUES(10,1,'Fixture item',11),(11,2,'Hidden item',10);
INSERT INTO item_property(item_id,property_id,value,sort) VALUES(10,1,'1.5',0),(10,1,'2.5',1),(11,2,'5',0),(10,3,'7',0);
INSERT INTO item(id,user_id,title) VALUES(12,1,'Second fixture item');
INSERT INTO code(id,code,user_id,item_id,created_at) VALUES(1001,'fixture-duplicate',1,10,'2025-01-01 00:00:00'),(1002,'fixture-duplicate',1,12,'2025-01-01 00:00:00');
INSERT INTO code(id,code,user_id,created_at) VALUES(1003,'fixture-orphan',1,'2020-01-01 00:00:00'),(1004,'foreign-orphan',2,'2020-01-01 00:00:00');
INSERT INTO stock_operation(id,user_id,direction,comment,created_at) VALUES(10,1,'replenish','Fixture purchase','2026-01-01 10:00:00'),(11,2,'writeoff','Private movement','2026-01-02 10:00:00');
INSERT INTO stock_operation_item(id,operation_id,item_id,owner_id,item_title,quantity,before,after) VALUES(10,10,10,1,'Fixture item',5,0,5),(11,11,11,2,'Hidden item',1,5,4);
INSERT INTO label_list(id,user_id,title) VALUES(10,1,'Blank labels');
INSERT INTO code(id,code,user_id,label_list_id) VALUES(1005,'blank-fixture-001',1,10);
COMMIT;
