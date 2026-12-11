"""Reviewed scalar dependency graphs; no arbitrary code, URLs, retries or rollback."""
from verified_record_flow import ident, shape, record, object_schema


def catalog(openapi, approved):
    paths=openapi.get('paths') if type(openapi) is dict else None
    if type(paths) is not dict or not 1<=len(paths)<=32 or type(approved) is not list or not 1<=len(approved)<=8 or any(not ident(n) for n in approved) or len(set(approved))!=len(approved):
        raise ValueError('invalid reviewed catalog')
    out={}
    for name in approved:
        try:
            op=paths['/api/'+name]['post']
            if op['operationId']!=name or op['requestBody']['required'] is not True:raise ValueError('operation identity mismatch')
            req=object_schema(op['requestBody']['content']['application/json']['schema'])
            res=object_schema(op['responses']['200']['content']['application/json']['schema'])
        except (KeyError,TypeError,AttributeError) as exc:raise ValueError('invalid reviewed route') from exc
        out[name]=(req,res)
    return out


def compile_graph(plan,openapi,approved):
    if type(plan) is not dict or set(plan)!={'source','nodes'}:raise ValueError('invalid graph shape')
    source=shape(plan['source']);nodes=plan['nodes'];apis=catalog(openapi,approved)
    if type(nodes) is not list or not 1<=len(nodes)<=8:raise ValueError('invalid node count')
    known={'input':(source,())};compiled=[];used=set()
    def reference(ref,kind,guard):
        if type(ref) is not str or ref.count('.')!=1:raise ValueError('invalid reference')
        parent,field=ref.split('.')
        if parent not in known or known[parent][0].get(field)!=kind:raise ValueError('unknown, forward or mismatched reference')
        if not set(known[parent][1])<=set(guard):raise ValueError('conditional output may be absent')
        if parent=='input':used.add(field)
        return parent,field
    def extend(guard,ref,value):
        if any(r==ref for r,b in guard):raise ValueError('duplicate or contradictory guard')
        return (*guard,(ref,value))
    def condition(value,guard):
        if type(value) is not dict or set(value)!={'ref','equals'} or type(value['equals']) is not bool:raise ValueError('invalid boolean guard')
        return extend(guard,reference(value['ref'],'boolean',guard),value['equals'])
    def argument(value,kind,guard):
        if type(value) is str:return ('ref',reference(value,kind,guard))
        if type(value) is not dict or set(value)!={'select','true','false'}:raise ValueError('invalid typed join')
        selector=reference(value['select'],'boolean',guard)
        # Exactly one arm is read. Both possible values must be available
        # in their respective contexts, not merely type-compatible.
        yes=reference(value['true'],kind,extend(guard,selector,True))
        no=reference(value['false'],kind,extend(guard,selector,False))
        return ('select',selector,yes,no)
    for node in nodes:
        if type(node) is not dict or set(node)!={'operation','arguments','when'}:raise ValueError('invalid node')
        name=node['operation']
        if not ident(name) or name in known or name not in apis:raise ValueError('duplicate or unapproved operation')
        req,res=apis[name];args=node['arguments'];when=node['when'];guard=()
        if when is not None:
            conditions=when if type(when) is list else [when]
            if not 1<=len(conditions)<=3:raise ValueError('invalid guard depth')
            for term in conditions:guard=condition(term,guard)
        if type(args) is not dict or set(args)!=set(req):raise ValueError('argument fields differ')
        refs={k:argument(v,req[k],guard) for k,v in args.items()}
        known[name]=(res,guard);compiled.append((name,refs,req,res,guard))
    if used!=set(source):raise ValueError('unused source field')
    return source,compiled


def execute_graph(plan,openapi,approved,records,invoke):
    source,nodes=compile_graph(plan,openapi,approved)
    if type(records) is not list or not 1<=len(records)<=8:raise ValueError('invalid record count')
    inputs=[record(v,source) for v in records];trace=[]
    for i,v in enumerate(inputs):
        values={'input':v}
        def get(ref):return values[ref[0]][ref[1]]
        def resolve(expr):
            return get(expr[1]) if expr[0]=='ref' else get(expr[2] if get(expr[1]) is True else expr[3])
        for name,refs,req,res,guard in nodes:
            # Ordered short-circuiting is necessary when a later condition
            # reads the response of an operation skipped by an earlier one.
            if not all(get(ref) is expected for ref,expected in guard):
                trace.append({'record':i,'operation':name,'status':'skipped'});continue
            payload=record({k:resolve(expr) for k,expr in refs.items()},req)
            result=record(invoke('/api/'+name,dict(payload)),res);values[name]=result
            trace.append({'record':i,'operation':name,'status':'called','request':payload,'response':result})
    return {'trace':trace,'independently_verified':False,'scope':'bounded ordered DAG with nested guards and typed joins; no rollback or retry'}
