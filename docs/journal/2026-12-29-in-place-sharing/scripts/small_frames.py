"""Small frames through the Python call, both ways in one process, alternating."""
import json,os,sys,time,random,statistics as S
import polars as pl, polars_genson
random.seed(1)
def rec(i): return {"id":i,"name":f"n{i}","tags":["a","b"][:i%3],"at":{"x":i/2,"y":None if i%4 else 1}}
def ids(i): return {"m":{f"Q{i}_{j}":{"language":"en","value":"v","n":j} for j in range(12)}}
def claims(i): return {f"P{(i*7+j)%40}":[{"mainsnak":{"snaktype":"value","property":f"P{j}","datavalue":{"type":"string","value":"v"}},"rank":"normal","qualifiers":{f"P{j+1}":[{"hash":"h"}]}}] for j in range(8)}
SH={"flat":lambda i:{"a":i,"b":"s"},"record":rec,"ids":ids,"claims":claims}
for name,f in SH.items():
    for n in (1,5,10,12,20,50,100,1000,10000):
        df=pl.DataFrame({"j":[json.dumps(f(i)) for i in range(n)]})
        reps=max(9,min(1500,20000//n)); T={"0":[],"1":[]}; out={}
        for k in range(reps*2):
            m="01"[(k+k//2)%2]; os.environ["GENSON_IN_PLACE"]=m
            t=time.perf_counter(); out[m]=json.dumps(df.genson.infer_json_schema("j",ndjson=True)); T[m].append(time.perf_counter()-t)
        assert out["0"]==out["1"]
        a,b=(S.median(T[m])*1e6 for m in "01"); print(f"{name:7}{n:6} {a:9.0f}us {b:9.0f}us {a/b:5.2f}",flush=True)
