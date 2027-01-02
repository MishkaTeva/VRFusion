#pragma once
#include <cstdint>
#include <optional>

namespace vrfusion_native {
// Complete encoded scene-AU payload accepted by the local send path, NOT
// wire throughput, acknowledgements, decoded/displayed frames or latency.
class SceneRateWindow {
public:
 static constexpr uint64_t kMaxAuBytes=16ull*1024*1024;
 static constexpr uint64_t kMaxCount=1024;
 static constexpr uint64_t kMinWindowMs=900,kMaxWindowMs=2500;
 struct Report {uint64_t durationMs,count,bytes;};
 void SetEpoch(uint64_t epoch,uint64_t tick) noexcept {epoch_=epoch;start_=tick;count_=bytes_=0;invalid_=false;}
 void Completed(uint64_t epoch,uint64_t bytes) noexcept {
  if(!epoch_||(epoch_&1)||epoch!=epoch_||invalid_)return;
  if(bytes<5||bytes>kMaxAuBytes||count_>=kMaxCount){invalid_=true;return;}
  ++count_;bytes_+=bytes;
 }
 std::optional<Report> Drain(uint64_t epoch,uint64_t tick) noexcept {
  std::optional<Report> report;
  if(epoch&&!(epoch&1)&&epoch==epoch_&&start_&&tick>=start_&&!invalid_&&count_){
   const auto ms=tick-start_;
   if(ms>=kMinWindowMs&&ms<=kMaxWindowMs)report=Report{ms,count_,bytes_};
  }
  SetEpoch(epoch,tick);return report;
 }
private:
 uint64_t epoch_=0,start_=0,count_=0,bytes_=0;
 bool invalid_=false;
};
}
