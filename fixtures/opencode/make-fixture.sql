
CREATE TABLE session(id TEXT PRIMARY KEY, directory TEXT NOT NULL);
CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT NOT NULL, time_created INTEGER NOT NULL, data TEXT NOT NULL);
INSERT INTO session VALUES('ses_fixture1','/work/client-app');
INSERT INTO message VALUES('msg_oc_1','ses_fixture1',1764585600000,'{"role": "assistant", "providerID": "anthropic", "modelID": "claude-sonnet-4-5", "cost": 0, "tokens": {"total": 11469, "input": 65, "output": 79, "reasoning": 0, "cache": {"read": 510, "write": 10815}}, "path": {"cwd": "/work/client-app", "root": "/work/client-app"}, "time": {"created": 1764585600000, "completed": 1764585605000}}');
INSERT INTO message VALUES('msg_oc_2','ses_fixture1',1764585660000,'{"role": "assistant", "providerID": "opencode", "modelID": "big-pickle-free", "cost": 0, "tokens": {"total": 2000, "input": 1000, "output": 500, "reasoning": 0, "cache": {"read": 0, "write": 0}}, "path": {"cwd": "/work/client-app", "root": "/work/client-app"}, "time": {"created": 1764585660000, "completed": 1764585662000}}');
INSERT INTO message VALUES('msg_oc_3','ses_fixture1',1764585720000,'{"role": "user", "content": "hi"}');
