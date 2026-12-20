CREATE TRIGGER message_insert AFTER INSERT ON messages BEGIN
    INSERT INTO message_index(rowid,text) VALUES(new.rowid,new.text);
END;
