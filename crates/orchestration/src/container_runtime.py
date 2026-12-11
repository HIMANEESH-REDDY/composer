"""Fixed private OCI runtime. The HTTP graph and local verification helpers
are embedded at package time. No public listener or model-generated commands."""
def main_container():
    parser=argparse.ArgumentParser()
    parser.add_argument("action",choices=["smoke","serve","gateway"])
    parser.add_argument("--oracle-file",type=Path)
    parser.add_argument("--release")
    args=parser.parse_args()
    root=Path("/app/bundle")
    manifest=load(regular(root/"http-pipeline.json"))
    evidence=load(regular(root/"composer-construction-evidence.json"))
    proof=evidence["runtime"]["http_pipeline"]
    if sha(regular(root/"http-pipeline.json"))!=proof["manifest_sha256"]:raise ValueError("manifest integrity")
    env=environment();os.environ.clear();os.environ.update(env)
    dependency_check()
    if args.action!="gateway" and args.release is not None:raise ValueError("release only for gateway")
    if args.action=="smoke":
        oracle=load(regular(args.oracle_file,LIMIT) if args.oracle_file else sys.stdin.buffer.read(LIMIT+1))
        rid,manifest,_=verify_bundle(root,oracle)
        metrics=smoke(root,manifest,oracle,inline=OPTIMIZED_ADAPTERS)
        emit({"release":rid,"oracle_sha256":sha(canonical(oracle)),"container_acceptance_verified":True,"health":metrics})
        return
    if args.oracle_file:raise ValueError("oracle only for smoke")
    # The read-only image is launched by its verified local image ID.
    for step in manifest["steps"]:
        for name,digest in evidence["runtime"]["stage_proofs"][step["service"]]["source_sha256"].items():
            if not re.fullmatch(r"[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,127}",name):raise ValueError("invalid service file")
            digest_match(checked(root,step["service"]+"/"+step["bundle"]+"/"+name),digest)
    for name,digest in proof["adapter_sha256"].items():
        if not re.fullmatch(r"http-adapter-[0-7]\.py",name):raise ValueError("invalid adapter")
        digest_match(regular(root/name),digest)
    # Docker deployment is restricted to an image independently verified
    # before launch by the host manager. Persistent state is not smoke state.
    data=directory(Path("/data"))
    if args.action=="gateway":
        rid=sha(regular(root/"composer-construction-evidence.json"))
        if safe_id(args.release)!=rid:raise ValueError("gateway release mismatch")
        gateway(root,manifest,data,rid,Path("/config/token"),inline=OPTIMIZED_ADAPTERS)
        return
    waves,roots,sinks=validate_manifest(manifest)
    with ExitStack() as stack:
        ports,processes=start_services(root,manifest,data,stack,environment())
        emit({"healthy_services":health(ports,processes)})
        for line in iter(lambda:sys.stdin.buffer.readline(LIMIT+1),b""):
            value=load(line)
            if value=={"health":True}:emit({"healthy_services":health(ports,processes)});continue
            if type(value) is not dict or set(value)!={"requests"} or type(value["requests"]) is not list or not 1<=len(value["requests"])<=32:
                raise ValueError("invalid container request")
            health(ports,processes)
            emit(execute_requests(root,value["requests"],waves,roots,sinks,ports,inline=OPTIMIZED_ADAPTERS))
if __name__=="__main__":main_container()
