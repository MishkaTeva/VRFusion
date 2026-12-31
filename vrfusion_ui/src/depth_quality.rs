//! E4 camera-image coverage presentation. Missing measurements stay absent.
//! An edge bit describes an entire reported edge, not any one cell's cause.
use super::telemetry::DriverSample;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Cell {
    pub(super) percent: u8,
    pub(super) flagged_edge: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct GridPresentation {
    pub(super) cells: [[Cell; 3]; 3],
    pub(super) low_edge_bits: u8,
}
impl GridPresentation {
    pub(super) fn from_sample(sample: Option<DriverSample>, now: Instant) -> Option<Self> {
        let (values, bits) = sample?.depth_grid9(now)?;
        if bits > 15 || values.iter().any(|&v| v > 100) { return None; }
        let cells = std::array::from_fn(|r| std::array::from_fn(|c| Cell {
            percent: values[r * 3 + c],
            flagged_edge: (r == 0 && bits & 1 != 0) || (r == 2 && bits & 2 != 0)
                || (c == 0 && bits & 4 != 0) || (c == 2 && bits & 8 != 0),
        }));
        Some(Self {cells, low_edge_bits: bits})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn independently_present_grid_without_lcr_and_respect_age() {
        let received = Instant::now();
        let s = DriverSample::parse("DEPTH_AGE=100;DEPTH_GRID9=1,2,3,4,5,6,7,8,9;DEPTH_EDGE_BITS=6",received);
        assert_eq!(s.depth_coverage(received),None);
        let g = GridPresentation::from_sample(Some(s),received).unwrap();
        assert_eq!(g.cells.map(|row| row.map(|c| c.percent)),[[1,2,3],[4,5,6],[7,8,9]]);
        assert_eq!(g.cells.map(|row| row.map(|c| c.flagged_edge)),[[true,false,false],[true,false,false],[true,true,true]]);
        assert!(GridPresentation::from_sample(Some(s),received+Duration::from_millis(899)).is_some());
        assert!(GridPresentation::from_sample(Some(s),received+Duration::from_millis(900)).is_none());
        assert!(GridPresentation::from_sample(Some(s),received-Duration::from_millis(1)).is_none());
    }
    #[test]
    fn edge_masks_and_missing_are_distinct_from_zero_coverage() {
        let now=Instant::now();
        assert!(GridPresentation::from_sample(None,now).is_none());
        let partial=DriverSample::parse("DEPTH_COV=10,20,30;DEPTH_AGE=0",now);
        assert!(GridPresentation::from_sample(Some(partial),now).is_none());
        for bits in 0..=15 {
            let status=format!("DEPTH_AGE=0;DEPTH_GRID9=0,0,0,0,0,0,0,0,0;DEPTH_EDGE_BITS={bits}");
            let g=GridPresentation::from_sample(Some(DriverSample::parse(&status,now)),now).unwrap();
            assert_eq!(g.low_edge_bits,bits);
            assert_eq!(g.cells[1][1],Cell{percent:0,flagged_edge:false});
            assert_eq!(g.cells[0][1].flagged_edge,bits&1!=0);
            assert_eq!(g.cells[2][1].flagged_edge,bits&2!=0);
            assert_eq!(g.cells[1][0].flagged_edge,bits&4!=0);
            assert_eq!(g.cells[1][2].flagged_edge,bits&8!=0);
        }
        let malformed=DriverSample::parse("DEPTH_GRID9=101,0,0,0,0,0,0,0,0;DEPTH_EDGE_BITS=0;DEPTH_AGE=0",now);
        assert!(GridPresentation::from_sample(Some(malformed),now).is_none());
    }
}
