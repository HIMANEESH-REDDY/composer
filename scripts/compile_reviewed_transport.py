"""Compile a small typed transport from verified Rust batch interfaces.

No arbitrary Rust expressions, external source, dependency changes, or model
code. Each record is a fixed number of UTF-8 lines. Numeric outputs use
bounded integer JSON or an explicitly declared float quantization.
"""
import re
import json

def identifier(s):
    return isinstance(s,str) and re.fullmatch(r"[a-z][a-z0-9_]{0,47}",s) is not None and s not in {
        "as","break","const","continue","crate","else","enum","extern","false","fn","for","if","impl","in","let","loop","match","mod","move","mut","pub","ref","return","self","static","struct","super","trait","true","type","unsafe","use","where","while","async","await","dyn","try","gen"
    }

def compile_transport(package, proof, outputs):
    if not identifier(package) or proof.get("completed") is not True:
        raise ValueError("invalid package or incomplete batch")
    steps=proof.get("steps",[])
    if not 2<=len(steps)<=5 or proof.get("integrations_verified")!=len(steps):
        raise ValueError("invalid batch coverage")
    if not isinstance(outputs,dict) or len(outputs)!=len(steps):
        raise ValueError("output declarations must cover every step")
    fields=set()
    input_count=0
    code=[]
    for i,step in enumerate(steps):
        verified=step["verification"]
        name=step["alias"]
        if not identifier(name) or name not in outputs or verified.get("target_alias")!=name or verified.get("offline_tests_passed") is not True or verified.get("reviewed_archive_verified") is not True or verified.get("strict_registry_closure") is None:
            raise ValueError("unverified transport binding")
        signature=verified.get("target_signature")
        if not isinstance(signature,str): raise ValueError("missing compiler-verified signature")
        match=re.fullmatch(r"([a-z][a-z0-9_]*)\(([^()]*)\)->([a-z0-9]+)",signature)
        if not match or match[1]!=name: raise ValueError("unsupported signature")
        inputs=match[2].split(",")
        if not 1<=len(inputs)<=4 or any(t not in ("&str","&[u8]","String","char","u32","i32","bool","usize") for t in inputs):
            raise ValueError("unsupported input types")
        result=match[3]
        output=outputs[name]
        if not isinstance(output,dict) or set(output)-{"field","scale"} or not identifier(output.get("field")) or output["field"] in fields:
            raise ValueError("invalid output field")
        fields.add(output["field"])
        args=[]
        for j,kind in enumerate(inputs):
            var=f"arg_{input_count}"
            input_count+=1
            if input_count>12: raise ValueError("too many input fields")
            if kind=="&str": expr=f"{var}.as_str()"
            elif kind=="&[u8]": expr=f"{var}.as_bytes()"
            elif kind=="String": expr=var
            elif kind=="char": expr=f"{{ let mut c={var}.chars(); let x=c.next().expect(\"missing char\"); assert!(c.next().is_none()); x }}"
            else: expr=f"{var}.parse::<{kind}>().expect(\"invalid scalar\")"
            args.append(expr)
        var=f"result_{i}"
        code.append(f"        let {var} = {package}::{name}({','.join(args)});")
        if result in ("f32","f64"):
            scale=output.get("scale")
            if type(scale) is not int or not 1<=scale<=1000000: raise ValueError("explicit bounded float scale required")
            code.append(f"        let scaled_{i}=({var} as f64 * {scale}.0).round();")
            code.append(f"        assert!(scaled_{i}.is_finite() && scaled_{i}.abs() <= 9007199254740991.0);")
            expr=f"(scaled_{i} as i64).to_string()"
        elif result in ("u8","u16","u32","u64","usize","i8","i16","i32","i64","isize"):
            if "scale" in output: raise ValueError("scale only valid for float")
            code.append(f"        assert!(({var} as i128).abs() <= 9007199254740991);")
            expr=f"{var}.to_string()"
        elif result=="bool":
            if "scale" in output: raise ValueError("scale only valid for float")
            expr=f"{var}.to_string()"
        else: raise ValueError("unsupported output type")
        literal=json.dumps('"'+output["field"]+'":')
        code.append(f"        parts.push(format!(\"{{}}{{}}\", {literal}, {expr}));")
    first="        let Some(arg_0)=lines.next() else {break;};\n        let arg_0=arg_0.expect(\"invalid line\");"
    rest="\n".join(f'        let arg_{i}=lines.next().expect("incomplete record").expect("invalid line");' for i in range(1,input_count))
    return ("use std::io::{self,BufRead};\nfn main(){\n    let mut lines=io::stdin().lock().lines();\n    loop {\n"+first+"\n"+rest+
            "\n        let mut parts=Vec::<String>::new();\n"+"\n".join(code)+'\n        println!("{{{}}}",parts.join(","));\n    }\n}\n')

def encode_record(values):
    if not isinstance(values,(list,tuple)) or not 1<=len(values)<=12:
        raise ValueError("invalid transport record")
    if any(not isinstance(v,str) or "\r" in v or "\n" in v or "\x00" in v for v in values):
        raise ValueError("line transport accepts bounded single-line UTF-8 text")
    text="\n".join(values)+"\n"
    if len(text.encode("utf-8"))>4096: raise ValueError("record too large")
    return text
