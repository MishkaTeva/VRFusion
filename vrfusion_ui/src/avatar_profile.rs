// Match the driver profile protocol. No log or game data is read automatically.
pub(super) fn validated_code(input: &str) -> Option<String> {
    let input=input.trim();
    if input.len()>160 { return None; }
    let v: Vec<i32>=input.strip_prefix("VRFAV1:")?.split(',')
        .map(|x| x.trim().parse::<i32>().ok()).collect::<Option<_>>()?;
    if v.len()!=16 || v.chunks_exact(2).any(|p| !(-1000..=1000).contains(&p[0]) || !(-100..=1200).contains(&p[1])) { return None; }
    let (x,y)=(|i:usize| v[i*2],|i:usize| v[i*2+1]);
    if y(0)<250 || y(0)>850 || x(0).abs()>120 || y(1)<=y(0) || x(1).abs()>250 || y(2)>300 || y(3)>300 ||
        y(4)<=y(2)||y(5)<=y(3)||y(4)>y(0)+150||y(5)>y(0)+150||x(2)>x(3)||x(4)>x(5)||x(6)>=-70||x(7)<=70||
        y(6)<y(0)||y(7)<y(0) {return None;}
    Some(format!("VRFAV1:{}",v.iter().map(|n|n.to_string()).collect::<Vec<_>>().join(",")))
}
#[cfg(test)]
mod tests {
    use super::*;
    const GOOD:&str="VRFAV1:0,550,0,800,-100,30,100,30,-100,350,100,350,-300,820,300,820";
    #[test] fn profile_validation() {
        assert_eq!(validated_code(GOOD),Some(GOOD.into()));
        assert_eq!(validated_code(&format!("  {GOOD} ")),Some(GOOD.into()));
        for bad in ["VRFAV2:0,550,0,800,-100,30,100,30,-100,350,100,350,-300,820,300,820", "VRFAV1:0,550", "VRFAV1:0,550,0,800,-100,30,100,30,-100,350,100,350,300,820,-300,820", "VRFAV1:0,550,0,800,-100,30,100,30,-100,350,100,350,-300,820,300,820,10", "FBT_AUTO"] { assert!(validated_code(bad).is_none()); }
    }
}
