"""Isolated English POS/chunk pilot; never authorizes Composer construction.
Requires an existing textblob==0.19.0 installation. No network or installs.
"""
import argparse
import hashlib
import json
from importlib.metadata import version
from pathlib import Path
from textblob.en import tag
import textblob.en as en

# Reference decisions are evaluated after inference, never passed to tag().
# Expected surface actor, predicate, condition, and coordination type.
CASES = [
 ('replay','Borrowers browse tools and request reservations.','Borrowers','browse',None,'action'),
 ('replay','Librarians inspect drills and saws.','Librarians','inspect',None,'object'),
 ('replay','When an item is overdue, staff send a notice.','staff','send','When an item is overdue','none'),
 ('replay','Coordinators distribute seeds and compost.','Coordinators','distribute',None,'object'),
 ('replay','If stock is depleted, staff record a shortage.','staff','record','If stock is depleted','none'),
 ('replay','Visitors browse albums and tracks.','Visitors','browse',None,'object'),
 ('replay','When an import fails, editors log an error.','editors','log','When an import fails','none'),
 ('replay','Technicians register garments and issue collection tickets.','Technicians','register',None,'action'),
 ('replay','Customers choose colours and fabrics.','Customers','choose',None,'object'),
 ('replay','When a machine fails, technicians record the fault.','technicians','record','When a machine fails','none'),
 ('replay','Coordinators catalog lenses and filters.','Coordinators','catalog',None,'object'),
 ('replay','If clouds obstruct the sky, staff record a cancellation.','staff','record','If clouds obstruct the sky','none'),
 ('fresh','Dispatchers validate permits and notify drivers.','Dispatchers','validate',None,'action'),
 ('fresh','Engineers inspect pumps and pressure valves.','Engineers','inspect',None,'object'),
 ('fresh','When a shipment arrives, receivers scan the manifest.','receivers','scan','When a shipment arrives','none'),
 ('fresh','The archive opened in 1998.','The archive','opened',None,'none'),
 ('fresh','The observatory is located on a hill.','The observatory','is',None,'none'),
 ('fresh','Field officers measure rainfall and report flooding.','Field officers','measure',None,'action'),
 ('fresh','If a reading exceeds the limit, analysts review it.','analysts','review','If a reading exceeds the limit','none'),
 ('fresh','Members select books and maps.','Members','select',None,'object'),
 ('fresh','Operators pause and resume.','Operators','pause',None,'action'),
 ('fresh','The warehouse stores paper and ink.','The warehouse','stores',None,'object'),
 ('fresh','Volunteers photograph exhibits and upload images.','Volunteers','photograph',None,'action'),
 ('fresh','The association has three branches.','The association','has',None,'none'),
]

def analyze(source):
    """Bounded surface analysis. No intent classification, no execution authority."""
    tokens=[]; cursor=0
    for word,pos in tag(source):
        at=source.find(word,cursor)
        if at<0 or source[cursor:at].strip():
            raise ValueError('tagger did not preserve source tokens')
        tokens.append((word,pos,at,at+len(word)))
        cursor=at+len(word)
    if source[cursor:].strip(): raise ValueError('uncovered source suffix')
    start=0; condition=None
    if tokens and tokens[0][0].lower() in ('if','when','unless'):
        commas=[i for i,t in enumerate(tokens) if t[0]==',']
        if not commas: return dict(actor=None,predicate=None,condition=None,coordination='unresolved',tokens=tokens)
        c=commas[0]; condition=source[:tokens[c][2]].strip(); start=c+1
    verb=next((i for i in range(start,len(tokens)) if tokens[i][1].startswith('VB')),None)
    actor=predicate=None; coordination='none'
    if verb is not None and verb>start and all(t[1].startswith(('NN','JJ','PRP','DT','CD','POS')) for t in tokens[start:verb]):
        actor=source[tokens[start][2]:tokens[verb-1][3]]
        predicate=tokens[verb][0]
    else:
        coordination='unresolved'
    for i,t in enumerate(tokens):
        if i<start or t[0].lower()!='and' or t[1]!='CC': continue
        if predicate is None or i+1>=len(tokens) or i<=verb:
            coordination='unresolved'; break
        following=tokens[i+1][1]
        coordination='action' if following.startswith('VB') else 'object' if following.startswith(('NN','JJ','DT','PRP')) else 'unresolved'
        break
    return dict(actor=actor,predicate=predicate,condition=condition,coordination=coordination,tokens=tokens)

def main():
    p=argparse.ArgumentParser(); p.add_argument('report',type=Path); a=p.parse_args()
    if a.report.exists(): raise SystemExit('refusing to overwrite report')
    if version('textblob')!='0.19.0': raise SystemExit('expected textblob==0.19.0')
    fields=('actor','predicate','condition','coordination'); rows=[]
    for group,source,*expected in CASES:
        ref=dict(zip(fields,expected)); got=analyze(source)
        errors=[k for k in fields if got[k]!=ref[k]]
        rows.append(dict(group=group,source=source,expected=ref,actual=got,errors=errors))
    groups={}
    for group in ('replay','fresh'):
        subset=[x for x in rows if x['group']==group]
        groups[group]=dict(cases=len(subset),complete=sum(not x['errors'] for x in subset),fields={k:sum(k not in x['errors'] for x in subset) for k in fields})
    resources={p.name:hashlib.sha256(p.read_bytes()).hexdigest() for p in Path(en.__file__).parent.glob('en-*') if p.is_file()}
    report=dict(scope='isolated syntactic pilot; neither semantic acceptance nor application construction',textblob_version=version('textblob'),parser_resource_sha256=resources,groups=groups,observations=rows)
    a.report.write_text(json.dumps(report,indent=2)+'\n',encoding='utf-8')
    print(json.dumps(groups)); print('errors:',[(x['source'],x['errors']) for x in rows if x['errors']]); return int(any(x['errors'] for x in rows))

if __name__=='__main__': raise SystemExit(main())
