/** Concrete production authority for the headless F3 manual review state.
 * No alternate profile grant, no Apply and no weaker test-only production
 * branch: the existing ProfilePermit and exact draft are checked unchanged.
 */
use crate::{appkey_manual::{self,ReviewAuthority},profile_recipe::Draft,profile_session::ProfilePermit};

impl ReviewAuthority for ProfilePermit{
    type Base=Draft;
    fn review_valid(&self)->bool{self.valid_now()}
    fn same_review_scope(&self,other:&Self)->bool{
        self.selection()==other.selection()&&self.send_permit().same_epoch(&other.send_permit())
    }
}
pub(crate) type ManualAdvice=appkey_manual::ManualAdvice<ProfilePermit>;
