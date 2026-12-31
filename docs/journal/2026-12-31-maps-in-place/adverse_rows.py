import json,random,polars as pl
R=random.Random(7)
def rec(f,depth,lists):
    d={f'f{i}':(R.randrange(1000) if i%2 else 'v%d'%R.randrange(99)) for i in range(f)}
    if depth: d['n']=rec(f,depth-1,lists)
    if lists: d['l']=[{'a':R.randrange(9),'b':'x'} for _ in range(3)]
    return d
def w(n,rows): pl.DataFrame({'id':[str(i) for i in range(len(rows))],'row':rows}).write_parquet(f'/tmp/adv/{n}.parquet'); print(n,sum(map(len,rows))//1000,'KB')
def ids(rows,per,f,depth=0,lists=False,late=0.0,extra=None):
    k=0;o=[]
    for r in range(rows):
        m={}
        if r>=rows*late:
            for _ in range(per): m[f'Q{k}']=rec(f,depth,lists); k+=1
        else: m={'a':rec(f,depth,lists)}
        o.append(json.dumps({'id':r,'m':m}))
    return o
w('ids_f1',ids(20000,5,1)); w('ids_f3',ids(20000,5,3)); w('ids_f7',ids(20000,5,7)); w('ids_f12',ids(10000,5,12))
w('ids_nest3',ids(10000,5,1,3)); w('ids_nest6',ids(8000,4,1,6)); w('ids_lists',ids(10000,5,3,0,True)); w('ids_f3_late',ids(20000,5,3,late=.8)); w('ids_f12_late',ids(20000,5,12,late=.9))
w('ids_scalar',[json.dumps({'id':r,'m':{f'Q{r*6+i}':i for i in range(6)}}) for r in range(30000)])
big={f'Q{i}':rec(3,0,False) for i in range(200000)}
w('one_row_200k',[json.dumps({'id':0,'m':big})]+[json.dumps({'id':i,'m':{'Q1':rec(3,0,False)}}) for i in range(200)])
w('few_wide_ids',[json.dumps({'id':r,'m':{f'Q{r}_{i}':rec(12,0,False) for i in range(150)}}) for r in range(64)])
# maps of maps of ids; late map (20th key at the end); record of maps
w('id_of_id',[json.dumps({'id':r,'m':{f'Q{r}_{i}':{f'P{j}':{'v':j} for j in R.sample(range(300),4)} for i in range(3)}}) for r in range(10000)])
w('late_map_accum',[json.dumps({'id':i,'o':{f'k{i*20//200000}':i}}) for i in range(200000)])
w('late_map_last',[json.dumps({'id':i,'o':{f'k{j}':i for j in range(19)}}) for i in range(50000)]+['{"id":1,"o":{"k19":1,"kz":2}}'])
w('late_union',[json.dumps({'id':i,'m':{f'l{j}':{'t':'x','v':i} for j in R.sample(range(60),5)}}) for i in range(50000)]+['{"id":1,"m":{"l1":"plain"}}'])
w('dup_keys',['{"id":%d,"m":{"a":1,"b":2,"a":3}}'%i for i in range(50000)])
w('rec_of_maps',[json.dumps({'id':i,**{f'g{g}':{f'k{j}':j for j in R.sample(range(60),4)} for g in range(8)}}) for i in range(20000)])
