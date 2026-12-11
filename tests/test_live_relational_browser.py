"""Independent browser and database acceptance for generated relational bundles."""
import json, subprocess, tempfile, sqlite3, sys
from pathlib import Path
from contextlib import closing
from playwright.sync_api import sync_playwright, expect

binary = str(Path(sys.argv[1]).resolve())
def table(**columns):
    return {"columns": {"id":{"kind":"integer"}, **{k:{"kind":v} for k,v in columns.items()}}, "primary_key":["id"]}
fixtures = [
    ("library", "authors", "books", "author_id", "name", "title"),
    ("workshop", "machines", "jobs", "machine_id", "label", "description"),
]
for name,parent,child,fk,parent_text,child_text in fixtures:
    with tempfile.TemporaryDirectory(prefix="composer-relational-") as d:
        root=Path(d)
        spec={"schema":{"tables":{parent:table(**{parent_text:"text"}),child:table(**{fk:"integer",child_text:"text","active":"boolean"})}},
              "foreign_keys":[{"table":child,"column":fk,"references":parent}]}
        model=root/"model.json"; model.write_text(json.dumps(spec),encoding="utf-8")
        draft=json.loads(subprocess.check_output([binary,str(model)],text=True,timeout=20))
        assert draft["independently_verified"] is False
        assert set(draft["files"])=={"server.py","schema.sql","schema.json","client.mts","openapi.json","index.html","ui.js"}
        for filename,source in draft["files"].items(): (root/filename).write_text(source,encoding="utf-8")
        db=root/"state.sqlite"
        server=subprocess.Popen([sys.executable,str(root/"server.py"),"--database",str(db)],stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
        try:
            port=int(server.stdout.readline())
            with sync_playwright() as p:
                browser=p.chromium.launch(channel="msedge",headless=True)
                try:
                    page=browser.new_page()
                    page.goto(f"http://127.0.0.1:{port}/",timeout=15000)
                    expect(page.locator("#status")).to_have_text("Ready")
                    def operation(table,action,fields,want):
                        form=page.locator(f'form[data-operation="{table}_{action}"]')
                        for field,value in fields.items():
                            control=form.locator(f'input[name="{field}"]')
                            if isinstance(value,bool): control.set_checked(value)
                            else: control.fill(str(value))
                        form.get_by_role("button").click()
                        output=form.locator("..").locator("pre")
                        if isinstance(want,str): expect(output).to_contain_text(want)
                        else:
                            expect(output).to_have_text(json.dumps(want,indent=2))
                    row={"id":10,fk:1,child_text:"<script>literal</script>","active":True}
                    operation(child,"create",row,"Error 409")
                    operation(parent,"create",{"id":1,parent_text:"Original"},{"id":1,parent_text:"Original"})
                    # Response field order follows the schema's sorted column names.
                    operation(child,"create",row,dict(sorted(row.items())))
                    operation(child,"read",{"id":10},dict(sorted(row.items())))
                    row[child_text]="Updated";row["active"]=False
                    operation(child,"update",row,dict(sorted(row.items())))
                    operation(parent,"delete",{"id":1},"Error 409")
                    operation(child,"delete",{"id":10},{"id":10,"deleted":True})
                    operation(child,"read",{"id":10},"Error 404")
                    operation(parent,"read",{"id":1},{"id":1,parent_text:"Original"} if parent_text>"id" else {parent_text:"Original","id":1})
                    operation(child,"create",{**row,"id":11},dict(sorted({**row,"id":11}.items())))
                    second={**row,"id":12,child_text:"Second","active":True}
                    operation(child,"create",second,dict(sorted(second.items())))
                    def query(action,fields,expected):
                        form=page.locator(f'form[data-operation="{child}_{action}"]')
                        for field,value in fields.items():
                            control=form.locator(f'input[name="{field}"]')
                            if isinstance(value,bool): control.set_checked(value)
                            else: control.fill(str(value))
                        form.get_by_role("button").click()
                        out=form.locator("..").locator("pre")
                        expect(out).to_have_text(json.dumps(expected,indent=2))
                    query("page",{"limit":1,"offset":1},[dict(sorted(second.items()))])
                    query("by_active",{"limit":10,"offset":0,"match_value":False},[dict(sorted({**row,"id":11}.items()))])
                    joined=[{**dict(sorted({**row,"id":11}.items())),**{"parent_"+k:v for k,v in sorted({"id":1,parent_text:"Original"}.items())}},
                            {**dict(sorted(second.items())),**{"parent_"+k:v for k,v in sorted({"id":1,parent_text:"Original"}.items())}}]
                    query("join_"+fk,{"limit":10,"offset":0},joined)
                    invalid=page.request.post(f"http://127.0.0.1:{port}/api/{child}/page",data={"limit":101,"offset":0})
                    assert invalid.status==400
                    operation(child,"delete",{"id":12},{"id":12,"deleted":True})
                finally: browser.close()
            with closing(sqlite3.connect(db)) as conn:
                assert conn.execute(f'SELECT id,"{fk}","{child_text}",active FROM "{child}"').fetchall()==[(11,1,"Updated",0)]
                assert conn.execute("PRAGMA foreign_key_check").fetchall()==[]
                assert conn.execute(f'PRAGMA foreign_key_list("{child}")').fetchone()[2]==parent
            print(name+": browser CRUD, foreign-key rejection, independent rows PASS",flush=True)
        finally:
            server.terminate()
            server.wait(timeout=10)
print("Relational browser acceptance 2/2",flush=True)
