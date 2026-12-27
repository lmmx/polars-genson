import sys,re,json; sys.path.insert(0,'/tmp/q'); import drive
out=[]
for w in sys.argv[1:]:
    for m in ("batch","1"):
        r,p=drive.run(w,m,{'GENSON_STREAM_TRACE':'1'})
        L=p.stderr.splitlines(); tr=[l for l in L if l.startswith('[trace')]
        o={"workload":w,"mode":m,"aborts":len(tr)}
        if m=="batch":
            o["batches"]=[dict(re.findall(r"(\w+)=(\S+)",l)) for l in tr]
            print(w,"batch: aborts",len(tr),"waste% of batch", [round(100*int(b["at_byte"])/int(b["bytes"])) for b in o["batches"]][:20])
        else:
            o["stats"]=[l for l in L if "] streamed" in l]
            a=[dict(re.findall(r"(\w+)=(\S+)",l)) for l in tr]; o["rows"]=a[:50]
            print(w,"row:",len(tr),"at",[(x["row"],x["at"]+"/"+x["len"],x["kind"]) for x in a[:2]],o["stats"])
        out.append(o)
json.dump(out,open("aborts.json","w"),indent=1)
