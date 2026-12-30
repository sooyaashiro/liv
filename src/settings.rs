use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    pub private: bool,
    pub quota:u32,
    pub roots:Vec<String>,
    pub albums:BTreeSet<String>,
    pub hotkeys:[u8;3],
    pub theme: u8, // 0 sistema, 1 claro, 2 oscuro
    /// color: giro de tono y fuerza respecto al lavanda
    pub hue: f32,
    pub chroma: f32,
    /// fondo del tema oscuro: 0 cristal, 1 suave, 2 sólido
    pub glass: u8,
    pub tile: f32,
    pub layout: u8, // 0 mosaico, 1 columnas, 2 cuadrícula
    pub group: u8,  // 0 mes, 1 día, 2 año, 3 carpeta, 4 nada
    pub sort: u8,   // 0 fecha, 1 nombre, 2 tamaño, 3 duración, 4 resolución
    pub desc: bool,
    pub sidebar: bool,
    /// al entrar en una carpeta, todo lo de dentro junto y sin subcarpetas
    pub flat: bool,
    pub info: bool,
    pub favorites: BTreeSet<String>,
    pub hidden: Vec<String>,
    pub system: bool,
    pub min_kb: u32,
    /// versión de los ajustes, para mejorar valores de fábrica sin tocar lo que eligió la persona
    #[serde(default)]
    pub ver: u32,
    pub volume: f32,
    pub resume: BTreeMap<String, f32>,
    pub remember: bool,
    pub autonext: bool,
    /// desde un video, anterior y siguiente saltan las fotos
    pub only_video: bool,
    pub quality: u8, // 0 eficiente, 1 equilibrada, 2 alta, 3 máxima
    pub deband: bool,
    pub hwdec: bool,
    pub tone: String,
    pub sharp: f32,
    pub eq_on: bool,
    pub eq: [f32; 10],
    pub normalize: bool,
    pub night: bool,
    pub voice: bool,
    pub sub_scale: f32,
    pub sub_pos: f32,
    pub sub_border: f32,
    pub sub_color: u32,
    pub sub_bold: bool,
    pub sub_force: bool,
    pub slide_secs: f32,
    pub win: [f32; 2],
    pub maximized: bool,
    /// tamaño con el que se abre siempre; sin él, vuelve como se cerró
    pub open_size: Option<[f32; 2]>,
    /// abrir con un clic en vez de con doble clic
    pub one_click: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            private:false, quota:2048, roots:vec![],albums:Default::default(),hotkeys:[11,6,8],theme: 0,
            tile: 210.0,
            layout: 0,
            group: 0,
            sort: 0,
            desc: true,
            sidebar: true,
            flat: false,
            info: false,
            favorites: Default::default(),
            hidden: vec![],
            system: false,
            min_kb: 3,
            ver: 3,
            hue: 0.0,
            chroma: 1.0,
            glass: 0,
            volume: 100.0,
            resume: Default::default(),
            remember: true,
            autonext: true,
            only_video: true,
            quality: 2,
            deband: true,
            hwdec: true,
            tone: "auto".into(),
            sharp: 0.0,
            eq_on: false,
            eq: [0.0; 10],
            normalize: false,
            night: false,
            voice: false,
            sub_scale: 1.0,
            sub_pos: 96.0,
            sub_border: 2.0,
            sub_color: 0xffffff,
            sub_bold: false,
            sub_force: false,
            slide_secs: 4.0,
            win: [1320.0, 820.0],
            maximized: false,
            open_size: Some([1247.0, 752.0]),
            one_click: true,
        }
    }
}

static LAST:std::sync::Mutex<Option<serde_json::Value>>=std::sync::Mutex::new(None);
pub static FAILED:std::sync::atomic::AtomicBool=std::sync::atomic::AtomicBool::new(false);
impl Settings {
    pub fn load() -> Settings {
        let mut s: Settings = std::fs::read(crate::model::data_dir().join("ajustes.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if s.ver < 2 {
            // antes se ocultaba todo lo menor de 12 KB, fotos de Facebook y WhatsApp incluidas
            if s.min_kb == 12 {
                s.min_kb = 3;
            }
            s.ver = 2;
        }
        if s.ver < 3 {
            s.one_click = true;
            s.ver = 3;
        }

        s.layout=s.layout.min(3);
        s.sort=s.sort.min(4);
        s.group=s.group.min(6);
        s.tile=s.tile.clamp(90.,420.);
        if s.hotkeys.iter().enumerate().any(|(i,n)|!(2..=12).contains(n)||s.hotkeys[..i].contains(n)){s.hotkeys=[11,6,8];}
        s.quota=s.quota.clamp(64,32768);
        *LAST.lock().unwrap()=serde_json::to_value(&s).ok();
        s
    }
    pub fn save(&self) {
        if self.write_locked().is_err(){
            FAILED.store(true,std::sync::atomic::Ordering::Relaxed);
            crate::model::anota("No se pudieron guardar los ajustes");
        }
    }
    fn write_locked(&self)->std::io::Result<()>{
        let mut last=LAST.lock().unwrap();
        let f=crate::model::data_dir().join("ajustes.json");
        let lock=std::fs::File::options().create(true).truncate(false).read(true).write(true).open(f.with_extension("lock"))?;
        lock.lock()?;
        let cur=serde_json::to_value(self)?;
        let mut out=cur.clone();
        if let Some(base)=last.as_ref(){
            if f.exists(){
                let other:serde_json::Value=serde_json::from_slice(&std::fs::read(&f)?)?;
                for (k,v) in cur.as_object().unwrap(){
                    if other.get(k).is_none(){continue}
                    if v==&base[k]{out[k]=other[k].clone();}
                    else if k=="favorites" || k=="albums" || k=="hidden" {
                        let mut vals=other[k].as_array().cloned().unwrap_or_default();
                        if let (Some(old),Some(now))=(base[k].as_array(),v.as_array()){
                            vals.retain(|s|!old.contains(s)||now.contains(s));
                            for val in now {if !old.contains(val)&&!vals.contains(val){vals.push(val.clone());}}
                            out[k]=vals.into();
                        }
                    } else if k=="resume" && !self.resume.is_empty(){
                        if let Some(map)=other[k].as_object(){
                            for (path,t) in map{if base[k][path]==v[path]{out[k][path]=t.clone();}}
                            if let Some(old)=base[k].as_object(){for path in old.keys(){if !map.contains_key(path)&&base[k][path]==v[path]{out[k].as_object_mut().unwrap().remove(path);}}}
                        }
                    }
                }
            }
        }
        let tmp=f.with_extension(format!("{}.tmp",std::process::id()));
        std::fs::write(&tmp,serde_json::to_vec_pretty(&out)?)?;
        std::fs::rename(tmp,f)?;
        *last=Some(cur);
        Ok(())
    }
}
