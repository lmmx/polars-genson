import json,os,subprocess,statistics as S,sys
D="/home/user/data/";B="/home/user/bin/"
W=lambda c,f:(f"{c}_{f}",D+f"wd/{c}.parquet",f,"claims" if f=="claims" else "map:"+f)
y=lambda n:(n,D+("adv/" if os.path.exists(D+f"adv/{n}.ndjson") else "synth/")+n+".ndjson","-","claims" if n=="pp_claims" else "default")
SETS={"claims":[W(c,"claims") for c in("c0","s30","r50","s90")]+[y("pp_claims")]+[(p,D+f"misfit/misfit/{p}.parquet","claims","claims") for p in("p50-13","p50-7","p50-8","tail-1","tail-10","tail-5")],
"churn":[y(n) for n in("churn_records","churn_leaves","churn_giant","churn_lists","text_few","text_giant","text_small","pool_16","pool_64","late_churn","map_churn","skew","threads_30","threads_small")],
"adv":[y(n) for n in("giant_200k_40","giant_50k_200","giant_nest","nest_3","nest_6","nest_7","flat_1","flat_2","flat_4","flat_7","scalar_keys","twice","list_in_new","two_level")],
"few":[y(f"few_shapes_{n}") for n in (1000,10000,40000)]+[y("pool_16"),y("pool_64"),y("twice"),y("map_churn"),y("skew"),W("c0","claims"),y("pp_claims")],
"plain":[W(c,f) for c in("c0","s30","r50") for f in("labels","descriptions","aliases")]+[y(n) for n in("narrow","wide","deep_escaped","hetero","events","api_logs","nested","mixed","php_empties","late_refusal")]}
def run(a,p,c,m,T):
    b,i,*e=a
    r=subprocess.run([B+b,p,c,m],env={**os.environ,"GENSON_IN_PLACE":str(i),"RAYON_NUM_THREADS":T,**dict(x.split("=") for x in e)},capture_output=True,text=True)
    assert r.returncode==0,(a,p,r.stderr[-500:]); return json.loads(r.stdout)
if __name__=="__main__":
    sets,Ts,N=sys.argv[1],sys.argv[2],int(sys.argv[3]); A=[a.split(":") for a in sys.argv[4:]]
    print("base ms / speedups; then added RSS MB")
    for n,p,c,m in [x for s in sets.split(",") for x in SETS[s]]:
        for T in Ts.split(","):
            R=[[] for _ in A]
            for r in range(N):
                for i in (range(len(A)) if r%2==0 else reversed(range(len(A)))): R[i].append(run(A[i],p,c,m,T))
            ok=len({x["schema"] for a in R for x in a})==1
            w=[S.median(x["wall"] for x in a)*1e3 for a in R]; mem=[S.median(x["rss_kb"]-x["rss_before_kb"] for x in a)/1024 for a in R]
            print(f"{n:16}{T}T {w[0]:8.1f} | "+" ".join(f"{w[0]/x:5.2f}" for x in w[1:])+" | "+" ".join(f"{x:.0f}" for x in mem)+("" if ok else "  DIFF"),flush=True)
