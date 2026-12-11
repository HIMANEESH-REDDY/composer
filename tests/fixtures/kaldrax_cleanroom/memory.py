"""Independent, manually authored adapter over Python's SQLite standard library."""
import sqlite3
import time

class MemoryStore:
    def __init__(self, path):
        self.db = sqlite3.connect(path)
        self.db.execute("""CREATE TABLE IF NOT EXISTS memory (
          id INTEGER PRIMARY KEY, project TEXT NOT NULL, owner TEXT NOT NULL,
          body TEXT NOT NULL, shared INTEGER NOT NULL, approved INTEGER NOT NULL,
          expires REAL NOT NULL)""")
        self.db.commit()

    def add(self, project, owner, body, *, shared=False, expires):
        if not project or not owner or not body or not isinstance(expires, (int, float)):
            raise ValueError("invalid memory")
        with self.db:
            cur = self.db.execute(
                "INSERT INTO memory(project,owner,body,shared,approved,expires) VALUES(?,?,?,?,0,?)",
                (project,owner,body,int(shared),expires))
            return cur.lastrowid

    def review(self, project, owner, record_id):
        with self.db:
            return self.db.execute(
                "UPDATE memory SET approved=1 WHERE project=? AND owner=? AND id=?",
                (project,owner,record_id)).rowcount == 1

    def search(self, project, agent, query, *, now=None, limit=5):
        if not 1 <= limit <= 100:
            raise ValueError("invalid limit")
        now = time.time() if now is None else now
        words = set(query.casefold().split())
        rows = self.db.execute(
            "SELECT id,body FROM memory WHERE project=? AND (owner=? OR shared=1) AND approved=1 AND expires>?",
            (project,agent,now))
        ranked = []
        for ident, body in rows:
            score = len(words & set(body.casefold().split()))
            if score:
                ranked.append((-score, ident, body))
        return [body for _, _, body in sorted(ranked)[:limit]]

    def close(self):
        self.db.close()
