package com.vrfusion.tracker;

/** Post-startup local decoder input-PTS-to-Surface admission budget.
 * This is not a sender timestamp, network transit or display latency. */
final class LocalVideoAge {
    static final long MAX_US=100_000L;
    static boolean fresh(long ptsUs,long nowUs){
        return ptsUs>0&&nowUs>=ptsUs&&nowUs-ptsUs<MAX_US;
    }
    private LocalVideoAge(){}
}
