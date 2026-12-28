//! Runtime I1 subset. Only typed outcomes map to fixed canonical catalog entries.
// Existing private launcher detail is deliberately not part of this record.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) enum Code { Unknown, AckTimeout, CommandQueueFull, InvalidInput }
impl Code {
    pub fn id(self)->u16{match self{Self::Unknown=>0,Self::AckTimeout=>100,Self::CommandQueueFull=>104,Self::InvalidInput=>106}}
    pub fn symbol(self)->&'static str{match self{Self::Unknown=>"UNKNOWN",Self::AckTimeout=>"ACK_TIMEOUT",Self::CommandQueueFull=>"COMMAND_QUEUE_FULL",Self::InvalidInput=>"INVALID_INPUT"}}
    pub fn label(self,en:bool)->&'static str{match (self,en){
        (Self::Unknown,true)=>"Unknown error",(Self::Unknown,false)=>"Неизвестная ошибка",
        (Self::AckTimeout,true)=>"Control ACK timeout",(Self::AckTimeout,false)=>"Таймаут подтверждения (ACK)",
        (Self::CommandQueueFull,true)=>"Command queue full",(Self::CommandQueueFull,false)=>"Очередь команд заполнена",
        (Self::InvalidInput,true)=>"Invalid input",(Self::InvalidInput,false)=>"Некорректные входные данные",
    }}
    pub fn hint(self,en:bool)->&'static str{match (self,en){
        (Self::Unknown,true)=>"The cause is unclassified. Re-check in isolated mode without assuming a hardware fault.",
        (Self::Unknown,false)=>"Причина не классифицирована. Повторите проверку в изолированном режиме без предположений об аппаратном сбое.",
        (Self::AckTimeout,true)=>"No timely ACK was received; this alone does not prove the session lease expired.",
        (Self::AckTimeout,false)=>"Ответ на команду не получен вовремя; это не доказывает истечение аренды сессии.",
        (Self::CommandQueueFull,true)=>"The bounded command queue is full. Retry after a short pause.",
        (Self::CommandQueueFull,false)=>"Ограниченная очередь команд перегружена. Повторите запрос после короткой паузы.",
        (Self::InvalidInput,true)=>"The packet or parameter failed validation and was rejected with no side effects.",
        (Self::InvalidInput,false)=>"Пакет или параметр не прошёл проверку границ и был отклонён без побочных эффектов.",
    }}
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn runtime_subset_matches_canonical_catalog(){
        let catalog=include_str!("../../tools/diagnostics/error_catalog.json");
        for code in [Code::Unknown,Code::AckTimeout,Code::CommandQueueFull,Code::InvalidInput]{
            let marker=format!("\"code_id\": {},",code.id());
            let entry=catalog.split_once(&marker).unwrap().1.split_once('}').unwrap().0;
            assert!(entry.contains(&format!("\"symbol\": \"{}\"",code.symbol())));
            for en in [false,true]{
                let lang=if en{"en"}else{"ru"};
                assert!(entry.contains(&format!("\"label_{lang}\": \"{}\"",code.label(en))));
                assert!(entry.contains(&format!("\"hint_{lang}\": \"{}\"",code.hint(en))));
            }
        }
    }
}
