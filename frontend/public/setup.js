'use strict';
(async()=>{try{const r=await fetch('/api/version',{cache:'no-store',signal:AbortSignal.timeout(6000)});if(r.ok){const v=await r.json();if(typeof v.version==='string'&&v.version)document.title='HomeStore v'+v.version;}}catch{}})();
const form=document.getElementById('setup'),status=document.getElementById('status'),button=document.getElementById('submit');
const field=name=>form.elements.namedItem(name);
let ru={},current={},busy=false,languageEpoch=0;
const t=key=>current['setup.'+key]??ru['setup.'+key]??key;
async function dictionary(code){const r=await fetch('/locales/'+code+'.json',{cache:'no-store'});if(!r.ok)throw Error('Locale unavailable');return r.json();}
function renderAddresses(){const all=field('lan_ip').querySelector('option[value="0.0.0.0"]');if(all)all.textContent="0.0.0.0 — "+t("lan_all");}
function render(){document.documentElement.lang=field('locale').value;renderAddresses();document.querySelectorAll('[data-t]').forEach(e=>{e.textContent=t(e.dataset.t)});}
async function language(){const epoch=++languageEpoch;try{const d=await dictionary(field('locale').value);if(epoch!==languageEpoch)return;current=d;}catch{if(epoch!==languageEpoch)return;current=ru;}render();}
function sections(){for(const [id,show] of [['network',true],['admin',field('mode').value==='multi'],['pg',field('database').value==='postgres'],['s3',field('storage').value==='s3']]){
    const f=document.getElementById(id);f.hidden=!show;for(const e of f.querySelectorAll('input,select')){e.disabled=!show;e.required=show&&e.type!=='checkbox'&&e.name!=='password';}
}
    const lan=field('network_mode').value==='lan';
    document.getElementById('lan_warning').hidden=!lan;
    document.getElementById('lan_no_login').hidden=!lan||field('mode').value!=='single';
    document.getElementById('lan_field').hidden=!lan;field('lan_ip').disabled=!lan;field('lan_ip').required=lan;
}
for(const name of ['mode','database','storage','network_mode'])field(name).addEventListener('change',sections);
field('locale').addEventListener('change',language);
form.addEventListener('input',()=>{if(!busy){status.textContent='';status.className='';}});
sections();
field('listen_port').value=location.port||'80';
async function addresses(){try{const r=await fetch("/api/setup/addresses",{cache:"no-store"});if(!r.ok)return;const list=await r.json();if(!Array.isArray(list))return;const old=field("lan_ip").value;const ips=[...new Set(list.filter(x=>typeof x==="string"&&x!=="0.0.0.0")),"0.0.0.0"];field("lan_ip").replaceChildren(...ips.map(ip=>new Option(ip,ip)));field("lan_ip").value=ips.includes(old)&&field("network_mode").value==="lan"?old:ips[0];renderAddresses();}catch{renderAddresses();}}
void addresses();
(async()=>{try{ru=await dictionary('ru');current=ru;const r=await fetch('/locales/index.json',{cache:'no-store'});if(r.ok){const list=await r.json();if(Array.isArray(list)&&list.length){field('locale').replaceChildren(...list.map(x=>new Option(x.label,x.value)));field('locale').value='ru';}}}catch{}render();})();
form.addEventListener('submit',async e=>{
    e.preventDefault();if(busy)return;
    const value=name=>field(name).value;
    const body={locale:value('locale'),single_user_mode:value('mode')==='single',database:value('database'),storage:value('storage'),listen_port:Number(value('listen_port'))};
    if(value('network_mode')==='lan'){
        body.lan_ip=value('lan_ip').trim();
        if(body.single_user_mode&&!window.confirm(t('lan_no_login')))return;
    }
    if(!body.single_user_mode)body.admin={name:value('name'),email:value('email'),password:value('admin_password')};
    if(body.database==='postgres')body.postgres={host:value('host'),port:Number(value('port')),database:value('database_name'),user:value('user'),password:value('password'),ssl_mode:value('ssl_mode')};
    if(body.storage==='s3')body.s3={endpoint:value('endpoint'),region:value('region'),bucket:value('bucket'),access_key:value('access_key'),secret_key:value('secret_key'),path_style:field('path_style').checked};
    busy=true;for(const element of form.elements)element.disabled=true;status.className='';status.textContent=t('checking');
    try{
        const r=await fetch('/api/setup',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body)});
        const result=await r.json();
        if(!r.ok||result.ok!==true){
            const fieldName=Object.keys(result.errors??{})[0]??'setup';
            const suffix=fieldName.startsWith('database')?'db':fieldName==='s3'?'s3':fieldName==='storage'?'storage':['name','email','password'].includes(fieldName)?'admin':'general';
            const detail=body.locale==='ru'&&typeof result.message==='string'?': '+result.message:'';
            throw Error(t('error')+' ('+t(suffix==='db'?'db':suffix==='s3'||suffix==='storage'?'storage':suffix==='admin'?'mode':'title')+')'+detail);
        }
        document.cookie='home-store-locale='+encodeURIComponent(body.locale)+'; Path=/; SameSite=Lax';
        status.textContent=t('success');
        const target=new URL(location.href);target.port=String(result.port||body.listen_port);target.pathname='/';target.search='';target.hash='';
        if(target.origin!==location.origin){
            // Cross-origin response bodies are intentionally inaccessible. Wait
            // for the new socket to answer, then navigate to its own origin.
            for(let i=0;i<60;i++){try{await fetch(new URL('/api/health',target),{mode:'no-cors',cache:'no-store',signal:AbortSignal.timeout(1000)});location.replace(target.href);return;}catch{}await new Promise(r=>setTimeout(r,500));}
            location.replace(target.href);return;
        }
        // Wait for the normal API, not merely the wizard's successful POST.
        for(let i=0;i<120;i++){try{const res=await fetch('/api/health',{cache:'no-store'});if(res.ok&&(await res.json()).status==='ok'){location.replace('/');return;}}catch{}await new Promise(r=>setTimeout(r,500));}
        throw Error(t('error'));
    }catch(error){status.className='error';status.textContent=error instanceof Error?error.message:t('error');busy=false;for(const element of form.elements)element.disabled=false;sections();}
});
