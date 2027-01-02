// CPU only. Exercise the consumer's result line without opening a stream.
#define wmain unused_consumer_wmain
#include "consumer.cpp"
#undef wmain
#include <cstdlib>
#include <new>
#include <sstream>

// Count ordinary C++ allocations only inside this single-threaded test binary.
static size_t allocations = 0;
void* operator new(size_t size) {
    if (void* p = std::malloc(size ? size : 1)) {
        ++allocations;
        return p;
    }
    throw std::bad_alloc();
}
void operator delete(void* p) noexcept { std::free(p); }
void operator delete(void* p, size_t) noexcept { std::free(p); }

static void checkWindow() {
    Consumer::Stats stats;
    req(stats.mean() == 0 && stats.p95() == 0, "empty window");
    std::vector<double> samples;
    double sum = 0;
    for (int i = 0; i < 1801; ++i) {
        // Include ties, fractional milliseconds and outliers across three wraps.
        const double value = i % 23 == 0 ? 500.0 : ((i * 47) % 103) / 10.0;
        stats.push(value);
        samples.push_back(value);
        sum += value;
        const size_t count = (std::min)(samples.size(), size_t{600});
        std::vector<double> tail(samples.end() - static_cast<ptrdiff_t>(count), samples.end());
        std::sort(tail.begin(), tail.end());
        req(stats.mean() == sum / samples.size(), "lifetime mean");
        req(stats.p95() == tail[count * 95 / 100], "rolling p95");
    }
}

int main() {
    checkWindow();
    Consumer c(Args{});
    const auto before = allocations;
    for (int i = 1; i <= 7200; ++i) {
        c.lag.push(i);
        c.age.push(8201.25 - i);
        ++c.sent;
    }
    const auto afterPush = allocations;
    const auto lag = c.lag.p95(), age = c.age.p95();
    const auto afterQuery = allocations;
    req(lag == 7171 && age == 1571.25, "independent last 600 samples");
    std::ostringstream result;
    c.writeResult(result, 60.0);
    req(result.str() ==
        "GPU_NATIVE_RESULT frames=7200 fps=120.000 skipped=0 bytes=0"
        " encode_send_avg_ms=3600.500 p95=7171.000 publication_to_send_avg_ms=4600.750"
        " p95=1571.250 dovi_normalized=0 src_p95_us=-1 enc_p95_us=-1 snd_p95_us=-1"
        " tot_p95_us=-1 corr_rej=0\n", "GPU_NATIVE_RESULT changed");
    std::cout << "window and result PASS, allocations for two stats: push="
              << afterPush - before << " p95=" << afterQuery - afterPush << '\n';
    return afterQuery == before ? 0 : 1;
}
