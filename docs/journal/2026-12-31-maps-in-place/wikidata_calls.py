# wikidata-pq's own calls on its real chunks: one process, warm-up then k timed calls; prints JSON
import sys,time,json,os,hashlib
import polars_genson as pg, pyarrow as pa, pyarrow.parquet as pq
f,col,fmt,known,k=sys.argv[1:6]; k=int(k); p=f'/tmp/wd/{f}.parquet'; d=f'/tmp/e2e/w{os.getpid()}'
o=dict(ndjson=True,wrap_root=col,map_threshold=0,map_encoding='kv',keep_columns=['id'],typed=True,output_format=fmt)
if col=='claims':
    o.update(unify_maps=True,force_field_types={'mainsnak':'record'},force_scalar_promotion={'mainsnak','datavalue','precision','latitude','longitude'},no_unify={'qualifiers'},
      extract_invariants={'labels':'id','property-labels':'property','unit-labels':'unit'},lookup_output_path=d+'_l',prune={'mainsnak__string','value__string','value','error'},prune_output_path=d+'_p')
    if f=='p50-8x': pass
if known=='known': o['avro_schema']=open('/tmp/wd/claims-before-172.avsc').read()
out=d+'_o'
def call():
    r=pg.normalise_from_parquet(p,col,out if fmt=='parquet' else None,**o)
    return pa.table(r) if fmt=='arrow' else None
from collections import Counter
r=call(); h=hashlib.sha256()
if r is not None:
    s=pa.BufferOutputStream()
    with pa.ipc.new_file(s,r.schema) as w: w.write_table(r.combine_chunks())
    h.update(s.getvalue()); del s
for x in ('_o','_l','_p'):
    if os.path.exists(d+x): h.update(open(d+x,'rb').read())
del r; t=[]
for _ in range(k):
    s=time.perf_counter(); r=call(); t.append((time.perf_counter()-s)*1e3); del r
for x in ('_o','_l','_p'):
    if os.path.exists(d+x): os.remove(d+x)
hwm=[l.split()[1] for l in open('/proc/self/status') if l.startswith('VmHWM')][0]
print(json.dumps(dict(t=t,h=h.hexdigest()[:16],mb=int(hwm)//1024)))
