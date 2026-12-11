"""Resolve dependencies from a reviewed, verified capsule manifest directory.

Only static runtime declarations are interpreted. Never execute setup.py,
build hooks, npm lifecycle scripts, or a model-generated command. Acquisition
of an independently reviewed local cache is deliberately a separate gate.
"""
import argparse
import ast
import configparser
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import sys
import tomllib

spec=importlib.util.spec_from_file_location("provisioner",Path(__file__).with_name("provision-library-runtime.py"))
p=importlib.util.module_from_spec(spec)
spec.loader.exec_module(p)

def poetry_constraint(value):
    # Deliberately narrow numeric constraints; no OR ranges, markers, extras,
    # path/VCS/URL dependencies or source overrides.
    p.require(isinstance(value,str) and len(value)<=128,"unsupported Poetry constraint")
    value=value.strip()
    numeric=r"(?:0|[1-9][0-9]{0,5})(?:\.(?:0|[1-9][0-9]{0,5})){0,2}"
    if value=="*":
        return ""
    if value.startswith("^") and re.fullmatch(numeric,value[1:]):
        raw=value[1:]
        parts=[int(v) for v in raw.split(".")]
        upper=parts+[0]*(3-len(parts))
        index=next((i for i,v in enumerate(upper) if v),len(parts)-1)
        upper[index]+=1
        upper[index+1:]=[0]*(2-index)
        return ">="+raw+",<"+".".join(map(str,upper))
    if re.fullmatch(numeric,value):
        return "=="+value
    p.require(re.fullmatch(r"(?:==|!=|>=|<=|>|<)\s*"+numeric+r"(?:\s*,\s*(?:==|!=|>=|<=|>|<)\s*"+numeric+r")*",value),
              "unsupported Poetry constraint")
    return re.sub(r"\s+","",value)


def poetry_requirements(document,root):
    tool=document.get("tool",{})
    poetry=tool.get("poetry") if isinstance(tool,dict) else None
    p.require(isinstance(poetry,dict),"static Poetry dependencies required")
    build=document.get("build-system",{})
    p.require(isinstance(build,dict) and build.get("build-backend")=="poetry.core.masonry.api"
              and not build.get("backend-path"),"unsupported Poetry build backend")
    p.require("project" not in document and "dependency-groups" not in document
              and "setuptools" not in tool and not (root/"requirements.txt").exists(),
              "conflicting Poetry dependency declarations")
    p.require(not any(k in poetry for k in ("source","extras","plugins","requires-plugins","build")),
              "unsupported Poetry dependency semantics")
    groups=poetry.get("group",{})
    p.require(isinstance(groups,dict) and set(groups)<= {"dev"},"unsupported Poetry dependency group")
    dependencies=poetry.get("dependencies")
    p.require(isinstance(dependencies,dict) and "python" in dependencies,"explicit Poetry Python constraint required")
    python_requires=poetry_constraint(dependencies["python"])
    lines=[]
    for name,value in dependencies.items():
        if name=="python":
            continue
        p.require(re.fullmatch(p.resolver.NAME,name) and re.sub(r"[-_.]+","-",name).lower()!="python",
                  "unsupported Poetry dependency name")
        lines.append(name+poetry_constraint(value))
    return lines,python_requires


def verify_python_runtime(base,requires):
    p.require(p.IMAGE.fullmatch(base) and p.docker("image","inspect",base,"--format","{{.Id}}")==base,
              "immutable Python base required")
    actual=p.docker("run","--rm","--pull=never","--network=none","--ipc=none",
                    "--read-only","--cap-drop=ALL","--security-opt=no-new-privileges",
                    "--pids-limit=32","--memory=128m","--cpus=1","--user","65534:65534",
                    "--entrypoint","python3",base,"-I","-S","-c",
                    "import sys; print('.'.join(map(str,sys.version_info[:3])) if sys.version_info.releaselevel == 'final' else 'unsupported')",
                    timeout=30)
    p.require(re.fullmatch(r"\d{1,6}\.\d{1,6}\.\d{1,6}",actual),"unsupported Python runtime version")
    version=tuple(map(int,actual.split(".")))
    for part in requires.split(",") if requires else []:
        op,raw=re.fullmatch(r"(==|!=|>=|<=|>|<)([0-9.]+)",part).groups()
        target=tuple(map(int,raw.split(".")))
        target=target+(0,)*(3-len(target))
        valid={"==":version==target,"!=":version!=target,">=":version>=target,
               "<=":version<=target,">":version>target,"<":version<target}[op]
        p.require(valid,"Python runtime violates Poetry constraint")
    return actual


def standalone_setup_requirements(raw):
    """Recognize a small declarative subset; never evaluate a setup script."""
    try:
        body = ast.parse(raw.decode("utf-8")).body
    except (UnicodeError, SyntaxError, RecursionError) as exc:
        raise ValueError("invalid static setup.py") from exc
    if body and isinstance(body[0], ast.Expr) and isinstance(body[0].value, ast.Constant) and isinstance(body[0].value.value, str):
        body = body[1:]
    p.require(len(body) == 2 and isinstance(body[0], ast.ImportFrom)
              and body[0].module == "setuptools" and body[0].level == 0,
              "unsupported setup.py statements")
    names = [a.name for a in body[0].names]
    p.require(len(names) == len(set(names)) and "setup" in names and set(names) <= {"setup", "find_packages"}
              and all(a.asname is None for a in body[0].names), "unsupported setup.py imports")
    call = body[1].value if isinstance(body[1], ast.Expr) else None
    p.require(isinstance(call, ast.Call) and isinstance(call.func, ast.Name)
              and call.func.id == "setup" and not call.args, "one declarative setup call required")
    allowed = {"name", "version", "description", "long_description", "long_description_content_type",
               "author", "author_email", "url", "license", "classifiers", "packages", "package_dir",
               "python_requires", "install_requires", "include_package_data", "zip_safe", "keywords"}
    fields = {}
    for kw in call.keywords:
        p.require(kw.arg in allowed and kw.arg not in fields, "unsupported or duplicate setup.py field")
        node = kw.value
        if kw.arg == "packages" and isinstance(node, ast.Call):
            p.require("find_packages" in names and isinstance(node.func, ast.Name)
                      and node.func.id == "find_packages" and not node.args
                      and len(node.keywords) <= 1
                      and all(k.arg == "where" and isinstance(k.value, ast.Constant)
                              and k.value.value in (".", "src") for k in node.keywords),
                      "unsupported static package discovery")
            fields[kw.arg] = None
        elif kw.arg == "long_description" and isinstance(node, ast.Call):
            # Accept the shape of a conventional README reference as metadata.
            # Do not open the referenced file or call either function.
            reader = node.func.value if isinstance(node.func, ast.Attribute) and node.func.attr == "read" else None
            p.require(not node.args and not node.keywords and isinstance(reader, ast.Call)
                      and isinstance(reader.func, ast.Name) and reader.func.id == "open"
                      and not reader.keywords and len(reader.args) == 1
                      and isinstance(reader.args[0], ast.Constant)
                      and reader.args[0].value in ("README.md", "README.rst", "README.txt"),
                      "unsupported setup.py description expression")
            fields[kw.arg] = None
        else:
            try:
                # Literal metadata only; no calls, variables, or comprehensions.
                p.require(all(isinstance(n, (ast.Constant, ast.List, ast.Tuple, ast.Dict, ast.Load))
                              for n in ast.walk(node)), "dynamic setup.py field refused")
                fields[kw.arg] = ast.literal_eval(node)
            except (ValueError, TypeError, RecursionError) as exc:
                raise ValueError("nonliteral setup.py field refused") from exc
    lines = fields.get("install_requires")
    requires = fields.get("python_requires")
    p.require(isinstance(lines, list) and all(isinstance(x, str) for x in lines),
              "explicit literal install_requires list required")
    p.require(isinstance(requires, str) and requires.startswith(("==", "!=", ">=", "<=", ">", "<")),
              "explicit static Python version constraint required")
    return lines, poetry_constraint(requires)


def static_requirements(ecosystem,root):
    def read(name):
        path=root/name
        p.require(p.regular(path) and path.stat().st_size<=128*1024,"unsafe or oversized manifest")
        data=path.read_bytes()
        return data,{"path":name,"sha256":hashlib.sha256(data).hexdigest()}
    if ecosystem=="npm":
        raw,evidence=read("package.json")
        def unique_object(pairs):
            result={}
            for key,value in pairs:
                p.require(key not in result,"duplicate JSON manifest key")
                result[key]=value
            return result
        m=json.loads(raw,object_pairs_hook=unique_object)
        p.require(isinstance(m,dict),"invalid package manifest")
        p.require(not any(m.get(k) for k in ("peerDependencies","optionalDependencies","bundledDependencies","bundleDependencies","workspaces","overrides")),
                  "unsupported nonstandard runtime dependency semantics")
        req=m.get("dependencies",{})
    elif ecosystem=="python":
        if (root/"setup.cfg").exists():
            p.require(not any((root/name).exists() for name in ("pyproject.toml","requirements.txt","setup.py")),
                      "conflicting setuptools configuration refused")
            raw,evidence=read("setup.cfg")
            cfg=configparser.ConfigParser(interpolation=None,strict=True)
            try:
                cfg.read_string(raw.decode("utf-8"))
            except configparser.Error as exc:
                raise ValueError("invalid static setuptools configuration") from exc
            p.require(not cfg.defaults() and set(cfg.sections()) <= {"metadata","options","options.packages.find"}
                      and cfg.has_section("options"),"unsupported setuptools sections")
            options=cfg["options"]
            p.require(set(options) <= {"install_requires","python_requires","packages","py_modules",
                      "package_dir","zip_safe","include_package_data"}
                      and "install_requires" in options,"explicit static setuptools runtime requirements required")
            lines=[line.strip() for line in options["install_requires"].splitlines() if line.strip()]
            if "python_requires" in options:
                value=options["python_requires"].strip()
                p.require(value.startswith(("==","!=",">=","<=",">","<")),"unsupported Python version constraint")
                evidence["python_requires"]=poetry_constraint(value)
        elif (root/"pyproject.toml").exists():
            raw,evidence=read("pyproject.toml")
            document=tomllib.loads(raw.decode("utf-8"))
            project=document.get("project")
            tool=document.get("tool",{})
            p.require(isinstance(tool,dict),"invalid build-tool metadata")
            if "poetry" in tool:
                lines,evidence["python_requires"]=poetry_requirements(document,root)
            else:
                p.require(isinstance(project,dict),"static PEP 621 dependencies required")
                dynamic=project.get("dynamic",[])
                p.require(isinstance(dynamic,list) and "dependencies" not in dynamic,
                          "dynamic project dependencies refused")
                tool=document.get("tool",{})
                p.require(isinstance(tool,dict),"invalid build-tool metadata")
                setuptools=tool.get("setuptools",{})
                p.require(isinstance(setuptools,dict),"invalid setuptools metadata")
                backend_dynamic=setuptools.get("dynamic",{})
                # A backend can reference a dependency file even when project.dependencies
                # looks empty. Such conflicting declarations are not a static closure.
                p.require(isinstance(backend_dynamic,dict) and "dependencies" not in backend_dynamic,
                          "dynamic setuptools dependencies refused")
                lines=project.get("dependencies",[])
        elif (root/"setup.py").exists() and not (root/"requirements.txt").exists():
            raw,evidence=read("setup.py")
            lines,evidence["python_requires"]=standalone_setup_requirements(raw)
        else:
            raw,evidence=read("requirements.txt")
            lines=[line.strip() for line in raw.decode("utf-8").splitlines() if line.strip() and not line.lstrip().startswith("#")]
        p.require(isinstance(lines,list),"invalid Python dependencies")
        req={}
        for line in lines:
            p.require(isinstance(line,str) and p.resolver.PY_REQ.fullmatch(line.strip()),"unsupported Python dependency declaration")
            match=re.match(p.resolver.NAME,line.strip())
            name=match.group()
            key=re.sub(r"[-_.]+","-",name).lower()
            p.require(key not in req,"duplicate normalized dependency")
            req[key]=line.strip()[match.end():]
    else:
        raise ValueError("unsupported ecosystem")
    p.require(isinstance(req,dict),"invalid dependency mapping")
    if req:
        p.resolver.validate(ecosystem,req)
    return req,evidence

def provision_from_manifest(ecosystem,root,cache,base):
    req,evidence=static_requirements(ecosystem,root)
    if "python_requires" in evidence:
        evidence["verified_python_runtime"]=verify_python_runtime(base,evidence["python_requires"])
    if req:
        proof=p.provision(ecosystem,req,cache,base)
    else:
        p.require(p.IMAGE.fullmatch(base) and p.docker("image","inspect",base,"--format","{{.Id}}")==base,"immutable base required")
        proof={"runtime_image_id":base,"ecosystem":ecosystem,"installation_exit_code":0,"behavior_verified":False,"no_runtime_dependencies_declared":True}
    proof.update(manifest=evidence,manifest_requirements=req,dependency_requirements_inferred_from_static_manifest=True)
    return proof

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ecosystem",choices=["python","npm"])
    parser.add_argument("--manifest-root",type=Path,required=True)
    parser.add_argument("--cache",type=Path,required=True)
    parser.add_argument("--base-image-id",required=True)
    parser.add_argument("--reviewed-local-cache",action="store_true",required=True)
    args=parser.parse_args()
    try:
        print(json.dumps(provision_from_manifest(args.ecosystem,args.manifest_root,args.cache,args.base_image_id),sort_keys=True))
        return 0
    except (ValueError,RuntimeError,OSError,KeyError) as exc:
        print(f"manifest provisioning refused: {exc}",file=sys.stderr)
        return 1
if __name__=="__main__":
    raise SystemExit(main())
