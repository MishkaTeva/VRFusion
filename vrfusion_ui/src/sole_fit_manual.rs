//! T4 measured-reference calculator. No automatic application, fallback or
//! device data source. All entries use one independently measured +Y-up frame.
pub(crate) const MAX_ROWS:usize=32;
/// The established bins, excluding the three exact ambiguous boundaries.
/// The guide and solver share this one table; it never invents measurements.
pub(crate) const DEPTH_BANDS:[(i32,i32);4]=[(1500,1924),(1926,2349),(2351,2774),(2776,3200)];
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) struct Row {pub depth_mm:i32,pub foot_y_mm:i32,pub floor_y_mm:i32}
impl Default for Row {fn default()->Self{Self{depth_mm:1500,foot_y_mm:0,floor_y_mm:0}}}
impl Row{
    fn bin(self)->Option<usize>{DEPTH_BANDS.iter().position(|&(lo,hi)|(lo..=hi).contains(&self.depth_mm))}
    pub(crate) fn offset(self)->Option<f64>{
        if !(-10000..=10000).contains(&self.foot_y_mm)||!(-10000..=10000).contains(&self.floor_y_mm){return None;}
        let delta=self.foot_y_mm-self.floor_y_mm;
        (-200..=200).contains(&delta).then_some(delta as f64)
    }
}
#[derive(Clone,Copy,Debug,PartialEq)]
pub(crate) struct Fit {pub depth_mm:[f64;4],pub offset_mm:[f64;4],pub rms_mm:f64,pub max_mm:f64}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Rejection{Invalid,Coverage,Residual}
impl Fit{
    // Same clamped envelope as SoleContactProfile. Display only; no pose use.
    pub fn at(&self,z:f64)->f64{
        if z<=self.depth_mm[0]{return self.offset_mm[0];}
        for i in 1..4{if z<=self.depth_mm[i]{let t=(z-self.depth_mm[i-1])/(self.depth_mm[i]-self.depth_mm[i-1]);return self.offset_mm[i-1]+t*(self.offset_mm[i]-self.offset_mm[i-1]);}}
        self.offset_mm[3]
    }
}
pub(crate) fn counts(rows:&[Row])->[usize;4]{let mut c=[0;4];for r in rows{if let Some(b)=r.bin(){c[b]+=1;}}c}
pub(crate) fn next_missing_band(rows:&[Row])->Option<usize>{counts(rows).iter().position(|&n|n<2)}
pub(crate) fn fit(rows:&[Row])->Result<Fit,Rejection>{
    if rows.len()>MAX_ROWS{return Err(Rejection::Invalid);}
    let(mut count,mut depth,mut offset)=([0;4],[0.;4],[0.;4]);
    for (i,&r) in rows.iter().enumerate(){
        let b=r.bin().ok_or(Rejection::Invalid)?;let v=r.offset().ok_or(Rejection::Invalid)?;
        if rows[..i].iter().any(|q|q.depth_mm==r.depth_mm){return Err(Rejection::Invalid);}
        count[b]+=1;depth[b]+=r.depth_mm as f64;offset[b]+=v;
    }
    if count.iter().any(|&v|v<2){return Err(Rejection::Coverage);}
    for i in 0..4 {depth[i]/=count[i] as f64;offset[i]=(offset[i]/count[i] as f64).clamp(-40.,40.);}
    let(mut hi,mut lo)=(offset,offset);
    for i in 1..4{let limit=0.03*(depth[i]-depth[i-1]);hi[i]=hi[i].min(hi[i-1]+limit);lo[i]=lo[i].max(lo[i-1]-limit);}
    for i in (1..4).rev(){let limit=0.03*(depth[i]-depth[i-1]);hi[i-1]=hi[i-1].min(hi[i]+limit);lo[i-1]=lo[i-1].max(lo[i]-limit);}
    for i in 0..4{offset[i]=(0.5*(lo[i]+hi[i])).clamp(-40.,40.);}
    let mut f=Fit{depth_mm:depth,offset_mm:offset,rms_mm:0.,max_mm:0.};let mut ss=0.;
    for &r in rows {let residual=(r.offset().ok_or(Rejection::Invalid)?-f.at(r.depth_mm as f64)).abs();ss+=residual*residual;f.max_mm=f.max_mm.max(residual);}
    f.rms_mm=(ss/rows.len() as f64).sqrt();
    if !f.rms_mm.is_finite()||f.rms_mm>25.{return Err(Rejection::Residual);}
    Ok(f)
}
/// Signed differences between the accepted numerical candidate and the exact
/// independently entered rows. No rejected candidate is published here.
#[derive(Clone,Debug,PartialEq)]
pub(crate) struct ResidualReport{pub signed_mm:Vec<f64>,pub largest:usize,pub max_mm:f64}
impl ResidualReport{
    fn accepted(rows:&[Row],fit:Fit)->Option<Self>{
        if rows.is_empty()||rows.len()>MAX_ROWS{return None;}
        let mut signed_mm=Vec::with_capacity(rows.len());let mut largest=0;let mut max_mm=0.;
        for (i,&r) in rows.iter().enumerate(){
            let residual=r.offset()?-fit.at(r.depth_mm as f64);
            if !residual.is_finite(){return None;}
            if residual.abs()>max_mm{largest=i;max_mm=residual.abs();}
            signed_mm.push(residual);
        }
        Some(Self{signed_mm,largest,max_mm})
    }
}
#[derive(Default)]
pub(crate) struct Draft{enabled:bool,pub entry:Row,pub confirmed:bool,rows:Vec<Row>,result:Option<Result<Fit,Rejection>>,editing:Option<usize>,entry_revision:u64}
impl Draft{
    pub fn clear(&mut self){let entry_revision=self.entry_revision.wrapping_add(1);*self=Self{entry_revision,..Self::default()};}
    pub fn reconcile(&mut self,allowed:bool){if !allowed&&(self.enabled||!self.rows.is_empty()||self.result.is_some()||self.editing.is_some()||self.confirmed||self.entry!=Row::default()){self.clear();}}
    pub fn open(&mut self,allowed:bool)->bool{self.clear();self.enabled=allowed;allowed}
    pub fn enabled(&self)->bool{self.enabled}
    pub fn rows(&self)->&[Row]{&self.rows}
    pub fn editing(&self)->Option<usize>{self.editing}
    /// Numeric widget identity changes on every new entry/edit/cancel/clear,
    /// so old edit text cannot overwrite an unrelated measured point.
    pub fn entry_revision(&self)->u64{self.entry_revision}
    fn reset_entry(&mut self){self.entry=Row::default();self.confirmed=false;self.entry_revision=self.entry_revision.wrapping_add(1);}
    pub fn result(&self)->Option<Result<Fit,Rejection>>{if self.enabled&&self.editing.is_none(){self.result}else{None}}
    pub fn residuals(&self)->Option<ResidualReport>{ResidualReport::accepted(&self.rows,self.result()?.ok()?)}
    fn valid_entry(&self,except:Option<usize>)->bool{self.enabled&&self.confirmed&&self.entry.bin().is_some()&&self.entry.offset().is_some()&&!self.rows.iter().enumerate().any(|(i,r)|Some(i)!=except&&r.depth_mm==self.entry.depth_mm)}
    pub fn can_add(&self)->bool{self.editing.is_none()&&self.rows.len()<MAX_ROWS&&self.valid_entry(None)}
    pub fn add(&mut self,allowed:bool)->bool{self.reconcile(allowed);if !self.can_add(){return false;}self.rows.push(self.entry);self.reset_entry();self.result=None;true}
    /// Correct an independently measured row without deleting the original.
    /// Until confirm/cancel, blocks removal, addition and recalculation.
    pub fn begin_edit(&mut self,allowed:bool,i:usize)->bool{
        self.reconcile(allowed);if !self.enabled||self.editing.is_some(){return false;}
        let Some(&entry)=self.rows.get(i)else{return false;};
        self.reset_entry();self.entry=entry;self.editing=Some(i);true
    }
    pub fn can_replace(&self)->bool{self.editing.is_some_and(|i|self.rows.get(i).is_some()&&self.valid_entry(Some(i)))}
    pub fn replace(&mut self,allowed:bool)->bool{
        self.reconcile(allowed);if !self.can_replace(){return false;}
        let Some(i)=self.editing else{return false;};
        if self.rows[i]!=self.entry{self.rows[i]=self.entry;self.result=None;}
        self.editing=None;self.reset_entry();true
    }
    pub fn cancel_edit(&mut self,allowed:bool)->bool{
        self.reconcile(allowed);if self.editing.take().is_none(){return false;}
        self.reset_entry();true
    }
    pub fn remove(&mut self,allowed:bool,i:usize)->bool{self.reconcile(allowed);if !self.enabled||self.editing.is_some()||i>=self.rows.len(){return false;}self.rows.remove(i);self.result=None;true}
    pub fn calculate(&mut self,allowed:bool){self.reconcile(allowed);if self.enabled&&self.editing.is_none(){self.result=Some(fit(&self.rows));}}
}

#[cfg(test)]
mod tests{
    use super::*;
    fn row(depth_mm:i32,delta:i32)->Row{Row{depth_mm,foot_y_mm:1000+delta,floor_y_mm:1000}}
    #[test]fn coverage_clamp_and_no_fallback(){
        let mut p:Vec<_>=[1550,1800,2000,2250,2400,2650,2800,3150].iter().map(|&d|row(d,20)).collect();
        let f=fit(&p).unwrap();assert_eq!(counts(&p),[2;4]);assert_eq!(f.offset_mm,[20.;4]);assert_eq!(f.rms_mm,0.);assert_eq!(f.at(1500.),20.);assert_eq!(f.at(3200.),20.);
        assert_eq!(fit(&p[..7]),Err(Rejection::Coverage));p[7]=p[6];assert_eq!(fit(&p),Err(Rejection::Invalid));p[7]=row(3150,200);assert_eq!(fit(&p),Err(Rejection::Residual));
        for d in [1499,1925,2350,2775,3201]{assert!(row(d,0).bin().is_none());}assert!(row(1500,0).bin().is_some()&&row(3200,0).bin().is_some());
    }
    #[test]fn envelope_and_consistency(){
        let depths=[1550,1800,2000,2250,2400,2650,2800,3150];let mut accepted=0;
        for a in -40..=40{for b in -40..=40{let p:Vec<_>=depths.iter().enumerate().map(|(i,&d)|row(d,if i%4<2{a}else{b})).collect();
            if let Ok(f)=fit(&p){accepted+=1;for i in 1..4{assert!((f.offset_mm[i]-f.offset_mm[i-1]).abs()<=0.03*(f.depth_mm[i]-f.depth_mm[i-1])+1e-10);}
                assert!(f.offset_mm.iter().all(|v|v.abs()<=40.)&&f.rms_mm<=25.);assert_eq!(f.at(0.),f.offset_mm[0]);assert_eq!(f.at(4000.),f.offset_mm[3]);}
        }}assert!(accepted>0&&accepted<6561);
    }
    #[test]fn guide_bands_match_every_old_depth_boundary_and_never_fill_entry(){
        let mut d=Draft::default();d.open(true);let original=d.entry;
        for depth in 1490..=3210{
            let old=if (1500..=3200).contains(&depth)&&![1925,2350,2775].contains(&depth){Some(((depth-1500)/425).min(3) as usize)}else{None};
            assert_eq!(row(depth,0).bin(),old,"depth={depth}");
        }
        assert_eq!(next_missing_band(d.rows()),Some(0));assert_eq!(d.entry,original);assert!(!d.confirmed);
        for (i,&depth) in [1550,1800,2000,2250,2400,2650,2800,3150].iter().enumerate(){
            d.entry=row(depth,10);d.confirmed=true;assert!(d.add(true));
            let before=d.entry;assert_eq!(next_missing_band(d.rows()),if i==7{None}else{Some((i+1)/2)});assert_eq!(d.entry,before);assert!(!d.confirmed);
        }
    }
    fn complete_draft()->Draft{
        let mut d=Draft::default();d.open(true);
        for (depth,delta) in [(1550,0),(1800,10),(2000,5),(2250,12),(2400,8),(2650,7),(2800,10),(3150,10)]{d.entry=row(depth,delta);d.confirmed=true;assert!(d.add(true));}
        d.calculate(true);assert!(d.result().unwrap().is_ok());d
    }
    #[test]fn correction_retains_original_rejects_duplicate_and_invalidates_only_confirmed_change(){
        let mut d=complete_draft();let original=d.rows().to_vec();let result=d.result();let revision=d.entry_revision();
        assert!(d.begin_edit(true,0));assert_ne!(d.entry_revision(),revision);assert_eq!(d.editing(),Some(0));assert_eq!(d.entry,original[0]);
        assert!(!d.confirmed&&d.result().is_none()&&d.residuals().is_none());assert_eq!(d.rows(),original);
        assert!(!d.add(true)&&!d.remove(true,1)&&!d.begin_edit(true,1));d.calculate(true);assert!(d.result().is_none());
        for invalid in [row(original[1].depth_mm,0),row(1925,0),row(1550,201)]{
            d.entry=invalid;d.confirmed=true;assert!(!d.can_replace()&&!d.replace(true));assert_eq!(d.rows(),original);
        }
        assert!(d.cancel_edit(true));assert_eq!(d.rows(),original);assert_eq!(d.result(),result);
        assert!(d.begin_edit(true,0));d.confirmed=true;assert!(d.can_replace()&&d.replace(true));assert_eq!(d.result(),result); // unchanged confirmed row
        assert!(d.begin_edit(true,0));d.entry=row(1600,11);assert!(!d.replace(true));d.confirmed=true;assert!(d.replace(true));
        assert_eq!(d.rows()[0],row(1600,11));assert_eq!(&d.rows()[1..],&original[1..]);assert!(d.result().is_none());
        assert!(d.begin_edit(true,0));let revision=d.entry_revision();d.reconcile(false);assert_ne!(d.entry_revision(),revision);
        assert!(!d.enabled()&&d.rows().is_empty()&&d.editing().is_none()&&d.result().is_none()&&!d.confirmed);
        assert!(!d.replace(true));assert!(d.open(true));assert_eq!(d.entry,Row::default());
    }
    #[test]fn residual_uses_only_exact_accepted_candidate_and_current_rows(){
        let mut d=complete_draft();let fit=d.result().unwrap().unwrap();let report=d.residuals().unwrap();
        let expected:Vec<_>=d.rows().iter().map(|r|r.offset().unwrap()-fit.at(r.depth_mm as f64)).collect();
        assert_eq!(report.signed_mm,expected);assert_eq!(report.max_mm,fit.max_mm);assert_eq!(report.signed_mm[report.largest].abs(),fit.max_mm);
        assert!(d.begin_edit(true,0));assert!(d.residuals().is_none());assert!(d.cancel_edit(true));assert_eq!(d.residuals(),Some(report));
        assert!(d.begin_edit(true,7));d.entry=row(3150,200);d.confirmed=true;assert!(d.replace(true));d.calculate(true);
        assert_eq!(d.result(),Some(Err(Rejection::Residual)));assert!(d.residuals().is_none());
    }
    #[test]fn draft_requires_explicit_independent_entry_and_retires(){
        let mut d=Draft::default();assert!(!d.open(false));assert!(d.open(true));
        for depth in [1550,1800,2000,2250,2400,2650,2800,3150]{d.entry=row(depth,10);assert!(!d.add(true));d.confirmed=true;assert!(d.add(true));}
        d.calculate(true);assert!(d.result().unwrap().is_ok());assert!(d.remove(true,0)&&d.result().is_none());d.calculate(true);assert_eq!(d.result(),Some(Err(Rejection::Coverage)));d.reconcile(false);assert!(d.rows().is_empty()&&!d.enabled()&&d.result().is_none());
    }
}
