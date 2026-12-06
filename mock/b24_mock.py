# -*- coding: utf-8 -*-
"""Имитация Битрикс24 для Задолбайки: только REST, без сети наружу.

Зачем: живой портал трогать нельзя. Мок отвечает так же, как Битрикс на
tasks.task.list (страницы по 50), и принимает записи, которые в тестах
должны проходить: task.elapseditem.add, tasks.task.update.

Запуск:
    python mock/b24_mock.py            # порт 8792
    python mock/b24_mock.py 8793       # другой порт

Проверка состояния:
    curl http://127.0.0.1:8792/mock/state
"""
import json
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8792
PAGE = 50

TASKS = [
    # месячные задачи постоянников за текущий месяц
    {"id": "5001", "title": "Работы по НИКОН за Декабрь", "status": "2",
     "deadline": None, "createdDate": "2026-12-01T09:00:00+03:00"},
    {"id": "5002", "title": "ЗАДАЧИ_АСТЗ_Декабрь", "status": "2",
     "deadline": "2026-12-20T18:00:00+03:00", "createdDate": "2026-12-01T09:05:00+03:00"},
    {"id": "5003", "title": "Коннект_Задачи_Декабрь", "status": "3",
     "deadline": None, "createdDate": "2026-12-02T10:00:00+03:00"},
    {"id": "5004", "title": "Волгаполимер декабрь", "status": "4",
     "deadline": None, "createdDate": "2026-12-02T10:10:00+03:00"},
    # месячная за прошлый месяц — тоже на доску
    {"id": "5009", "title": "Работы по НИКОН за Ноябрь", "status": "2",
     "deadline": None, "createdDate": "2026-12-03T09:00:00+03:00"},
    # обычные задачи
    {"id": "5005", "title": "Доработка отчёта по складу", "status": "2",
     "deadline": None, "createdDate": "2026-12-03T11:00:00+03:00"},
    {"id": "5008", "title": "АСТЗ срочно: печать этикеток", "status": "3",
     "deadline": "2026-12-10T12:00:00+03:00", "createdDate": "2026-12-04T09:30:00+03:00"},
    # эти не должны попасть: выполнено и отложено
    {"id": "5006", "title": "Списано в архив", "status": "5",
     "deadline": None, "createdDate": "2026-12-01T09:00:00+03:00"},
    {"id": "5007", "title": "Отложенная задача", "status": "6",
     "deadline": None, "createdDate": "2026-12-01T09:00:00+03:00"},
]

STATE = {"elapsed": [], "updated": []}


def as_like_bitrix(task):
    """Ответ Битрикса: поля верблюжьи, id строкой, лишние поля тоже есть."""
    return {
        "id": task["id"],
        "title": task["title"],
        "description": "",
        "status": task["status"],
        "subStatus": "1",
        "stageId": "0",
        "deadline": task.get("deadline"),
        "createdDate": task.get("createdDate"),
        "closedDate": None,
        "createdBy": "12",
        "responsibleId": "12",
        "groupId": "1",
        "group": {"id": "1", "name": "Работы"},
        "ufCrmTask": [],
    }


class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):  # тише в консоли
        pass

    def _json(self, code, payload):
        data = json.dumps(payload, ensure_ascii=False).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path.startswith("/mock/state"):
            return self._json(200, {"tasks": len(TASKS), **STATE})
        self._json(404, {"error": "not found"})

    def do_POST(self):
        n = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(n) if n else b"{}"
        try:
            body = json.loads(raw.decode("utf-8") or "{}")
        except ValueError:
            return self._json(400, {"error": "bad json"})

        path = self.path.split("?")[0]
        if path.endswith("/tasks.task.list.json"):
            return self._list(body)
        if path.endswith("/task.elapseditem.add.json"):
            return self._elapsed(body)
        if path.endswith("/tasks.task.update.json"):
            STATE["updated"].append(body)
            return self._json(200, {"result": {"task": {"id": body.get("id")}}})
        self._json(404, {"error": "unknown method", "path": path})

    def _list(self, body):
        flt = body.get("filter") or {}
        want = flt.get("STATUS")
        if isinstance(want, (str, int)):
            want = [want]
        want = [str(x) for x in (want or [])]
        rows = [t for t in TASKS if not want or t["status"] in want]
        start = int(body.get("start") or 0)
        page = rows[start:start + PAGE]
        self._json(200, {
            "result": {
                "tasks": [as_like_bitrix(t) for t in page],
                "total": len(rows),
            },
            "time": {"start": 1, "finish": 2},
        })

    def _elapsed(self, body):
        rec = {
            "id": str(1000 + len(STATE["elapsed"])),
            "taskId": str(body.get("TASK_ID")),
            "userId": str(body.get("USER_ID")),
            "seconds": int(body.get("SECONDS") or 0),
            "comment": body.get("COMMENT") or "",
            "dateStart": body.get("DATE_START"),
        }
        STATE["elapsed"].append(rec)
        self._json(200, {"result": {"id": rec["id"]}})


if __name__ == "__main__":
    srv = ThreadingHTTPServer(("127.0.0.1", PORT), Handler)
    print("mock Б24: http://127.0.0.1:%d/rest/mock/" % PORT)
    srv.serve_forever()
