// Independent acceptance: the compiler never receives these expected outcomes.
import assert from 'node:assert/strict';
import {execFileSync, spawn} from 'node:child_process';
import {mkdtemp,writeFile,readFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {resolve,join} from 'node:path';
import {pathToFileURL} from 'node:url';
import {createInterface} from 'node:readline';
import {once} from 'node:events';

const binary=resolve(process.argv[2]);
const fixtures=[
  {
    name:'warehouse',
    requirement:`State stock as integer.
State label as text.
Component restock.
Accept quantity as integer.
Result as integer.
Update stock to add(stock,quantity).
Return add(stock,quantity).
End.
Component dispatch.
Accept quantity as integer.
Result as boolean.
Update stock to if(and(gt(quantity,0),ge(stock,quantity)),sub(stock,quantity),stock).
Return and(gt(quantity,0),ge(stock,quantity)).
End.
Component rename_item.
Accept name as text.
Result as text.
Update label to name.
Return name.
End.`,
    initial:{stock:5,label:'pens'},
    cases:[
      ['restock',{quantity:8},{stock:13,label:'pens',result:13}],
      ['dispatch',{quantity:4},{stock:9,label:'pens',result:true}],
      ['dispatch',{quantity:11},{stock:9,label:'pens',result:false}],
      ['rename_item',{name:'notebooks'},{stock:9,label:'notebooks',result:'notebooks'}],
    ],
    rejected:['restock',{quantity:9007199254740991}],
    final:['dispatch',{quantity:2},{stock:7,label:'notebooks',result:true}],
    stored:{stock:7,label:'notebooks'}
  },
  {
    name:'room',
    requirement:`State occupied as boolean.
State guest as text.
Component reserve.
Accept name as text.
Result as boolean.
Update occupied to true.
Update guest to if(occupied,guest,name).
Return not(occupied).
End.
Component release.
Result as boolean.
Update occupied to false.
Update guest to "".
Return occupied.
End.`,
    initial:{occupied:false,guest:''},
    cases:[
      ['reserve',{name:'Asha'},{occupied:true,guest:'Asha',result:true}],
      ['reserve',{name:'Noor'},{occupied:true,guest:'Asha',result:false}],
      ['release',{},{occupied:false,guest:'',result:true}],
      ['release',{},{occupied:false,guest:'',result:false}],
      ['reserve',{name:'Noor'},{occupied:true,guest:'Noor',result:true}]
    ],
    rejected:['reserve',{name:'x'.repeat(257)}],
    final:['release',{},{occupied:false,guest:'',result:true}],
    stored:{occupied:0,guest:''}
  }
];
async function launch(root){
  const child=spawn('python',[join(root,'server.py'),'--database',join(root,'state.sqlite')],{stdio:['ignore','pipe','pipe']});
  let errors='';
  child.stderr.on('data',d=>errors+=d);
  const lines=createInterface({input:child.stdout});
  let timer;
  try {
    const port=await Promise.race([
      once(lines,'line').then(([s])=>Number(s)),
      once(child,'exit').then(()=>{throw Error('server exited: '+errors)}),
      new Promise((_,fail)=>timer=setTimeout(()=>fail(Error('startup timeout')),10000))
    ]);
    assert.ok(Number.isInteger(port)&&port>0);
    return {child,origin:'http://127.0.0.1:'+port};
  }catch(e){child.kill();throw e}finally{clearTimeout(timer);lines.close()}
}
async function stop(server){
  if(server.child.exitCode!==null)return;
  const done=once(server.child,'exit');
  server.child.kill();
  await done;
}
for(const f of fixtures){
  const root=await mkdtemp(join(tmpdir(),'composer-fullstack-'));
  let server;
  const native=globalThis.fetch;
  try{
    const req=join(root,'requirement.txt'),initial=join(root,'initial.json');
    await writeFile(req,f.requirement);await writeFile(initial,JSON.stringify(f.initial));
    const draft=JSON.parse(execFileSync(binary,[req,initial],{encoding:'utf8',timeout:10000}));
    assert.equal(draft.independently_verified,false);
    assert.equal(draft.execution_authorized,false);
    for(const [name,source] of Object.entries(draft.files)){
      assert.match(name,/^(component_\d+\.py|server\.py|client\.mts|openapi\.json|schema\.(sql|json))$/);
      await writeFile(join(root,name),source);
    }
    assert.equal(await readFile(req,'utf8'),f.requirement);
    const client=await import(pathToFileURL(join(root,'client.mts')).href);
    server=await launch(root);
    globalThis.fetch=(path,opts)=>native(new URL(path,server.origin),{...opts,signal:AbortSignal.timeout(5000)});
    for(const [name,input,expected] of f.cases){
      assert.deepEqual(await client['call_'+name](input),expected);
    }
    await assert.rejects(client['call_'+f.rejected[0]](f.rejected[1]),/Unexpected HTTP status/);
    const forbidden=await native(server.origin+'/api/'+f.final[0],{method:'POST',headers:{'Content-Type':'application/json','Origin':'https://example.invalid'},body:JSON.stringify(f.final[1])});
    assert.equal(forbidden.status,403);
    await stop(server);server=undefined;
    server=await launch(root);
    assert.deepEqual(await client['call_'+f.final[0]](f.final[1]),f.final[2]);
    await stop(server);server=undefined;
    const stored=JSON.parse(execFileSync('python',['-c','import sqlite3,sys,json; db=sqlite3.connect(sys.argv[1]); db.row_factory=sqlite3.Row; print(json.dumps(dict(db.execute("SELECT * FROM application_state").fetchone())))',join(root,'state.sqlite')],{encoding:'utf8',timeout:10000}));
    assert.deepEqual(stored,{composer_id:1,...f.stored});
    console.log(f.name+': live generated HTTP + SQLite + restart + rejected operation PASS');
  }finally{
    globalThis.fetch=native;
    if(server)await stop(server);
    await rm(root,{recursive:true,force:true});
  }
}
console.log('Fullstack acceptance 2/2');
