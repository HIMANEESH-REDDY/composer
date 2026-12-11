"""Restricted Cargo root manifest admission. Cargo owns lock/feature resolution."""
from __future__ import annotations
import hashlib
import json
import re
import tomllib
from collections.abc import Mapping

PACKAGE = re.compile(r'[A-Za-z0-9][A-Za-z0-9_-]{0,63}\Z')
FEATURE = re.compile(r'[A-Za-z0-9_][A-Za-z0-9_.+-]{0,63}\Z')
VERSION = re.compile(r'[0-9A-Za-z.*+^~<>=, -]{1,128}\Z')
PACKAGE_METADATA = {'name','version','edition','publish','license','description','authors','repository','homepage','documentation','readme','keywords','categories','rust-version'}
DEPENDENCY_FIELDS = {'version','features','default-features','optional'}

def require(condition,message):
    if not condition:
        raise ValueError(message)

def token(value,pattern,message):
    require(isinstance(value,str) and pattern.fullmatch(value) is not None,message)
    return value

def canonical(value):
    return json.dumps(value,ensure_ascii=False,sort_keys=True,separators=(',',':')).encode('utf-8')

def unique_object(pairs):
    result={}
    for key,value in pairs:
        require(key not in result,'duplicate dependency field')
        result[key]=value
    return result

def dependency(value):
    if isinstance(value,str):
        if value.startswith('{'):
            value=json.loads(value,object_pairs_hook=unique_object)
        else:
            return {'version':token(value,VERSION,'invalid version constraint')}
    require(isinstance(value,dict) and set(value)<=DEPENDENCY_FIELDS,'unsupported dependency field')
    out={'version':token(value.get('version'),VERSION,'invalid version constraint')}
    for key in ('default-features','optional'):
        if key in value:
            require(type(value[key]) is bool,f'invalid {key} flag')
            out[key]=value[key]
    if 'features' in value:
        features=value['features']
        require(isinstance(features,list) and len(features)<=32,'invalid dependency feature list')
        out['features']=[token(f,FEATURE,'invalid dependency feature') for f in features]
        require(len(set(features))==len(features),'duplicate dependency feature')
    return out

def dependencies(values):
    require(isinstance(values,Mapping) and len(values)<=64,'invalid dependency table')
    return {token(k,PACKAGE,'invalid dependency identity'):dependency(v) for k,v in values.items()}

def features(values,deps):
    require(isinstance(values,Mapping) and len(values)<=64,'invalid root feature table')
    optional={k for k,v in deps.items() if v.get('optional',False)}
    graph={}
    hidden=set()
    for name,entries in values.items():
        token(name,FEATURE,'invalid root feature name')
        require(isinstance(entries,list) and len(entries)<=64,'invalid root feature members')
        require(all(isinstance(ref,str) and len(ref)<=130 for ref in entries),'invalid root feature reference')
        require(len(set(entries))==len(entries),'duplicate root feature reference')
        graph[name]=list(entries)
        for ref in entries:
            if ref.startswith('dep:'):
                target=ref[4:]
                require(target in optional,'dep: must name an optional direct dependency')
                hidden.add(target)
    implicit=optional-hidden
    for entries in graph.values():
        for ref in entries:
            if ref.startswith('dep:'):
                continue
            if '/' in ref:
                require(ref.count('/')==1,'invalid dependency feature path')
                left,right=ref.split('/')
                weak=left.endswith('?')
                name=left[:-1] if weak else left
                require(name in deps and (not weak or name in optional),'unknown or non-optional weak dependency')
                token(right,FEATURE,'invalid referenced dependency feature')
            else:
                require(ref in graph or ref in implicit,'unknown root feature or suppressed implicit feature')
    return graph

def validate_manifest(raw):
    require(isinstance(raw,str) and len(raw.encode('utf-8'))<=1024*1024,'invalid manifest size')
    doc=tomllib.loads(raw)
    require(set(doc)<={'package','dependencies','features'},'unsupported Cargo targets, build settings, sources or workspace')
    p=doc.get('package')
    require(isinstance(p,dict) and set(p)<=PACKAGE_METADATA,'unsupported package settings')
    token(p.get('name'),PACKAGE,'invalid root package name')
    token(p.get('version'),re.compile(r'[0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9.-]+)?(?:\+[A-Za-z0-9.-]+)?\Z'),'invalid root package version')
    require(p.get('edition')=='2021','only edition 2021 is admitted')
    if 'rust-version' in p:
        token(p['rust-version'],re.compile(r'[0-9]+\.[0-9]+(?:\.[0-9]+)?\Z'),'invalid MSRV')
    require(p.get('name')!='composer-native-resolver-probe','reserved root name')
    deps=dependencies(doc.get('dependencies',{}))
    graph=features(doc.get('features',{}),deps)
    return {'package':{k:p[k] for k in ('name','version','edition','rust-version') if k in p},'dependencies':deps,'features':graph}

def manifest_evidence(raw,reviewed_dependencies):
    plan=validate_manifest(raw)
    require(plan['dependencies']==dependencies(reviewed_dependencies),'reviewed dependencies differ from pinned upstream')
    return {'schema_version':1,'runtime_manifest_sha256':hashlib.sha256(raw.encode('utf-8')).hexdigest(),
            'reviewed_graph_sha256':hashlib.sha256(canonical(plan)).hexdigest(),'plan':plan}

def verify_runtime(raw,evidence):
    require(evidence.get('schema_version')==1,'unknown evidence schema')
    require(hashlib.sha256(raw.encode('utf-8')).hexdigest()==evidence.get('runtime_manifest_sha256'),'manifest bytes changed')
    actual=validate_manifest(raw)
    require(actual==evidence.get('plan') and hashlib.sha256(canonical(actual)).hexdigest()==evidence.get('reviewed_graph_sha256'),'runtime graph differs from reviewed plan')
    return actual
