package com.vrfusion.tracker;

/** A companion is exclusive of this process's HMD role. Never acquires or
 * changes the primary tracking lease; reservation is only made by local UI. */
final class CompanionRole {
    private static Object owner;
    static synchronized boolean reserve(Object candidate,boolean primaryIdle){
        if(candidate==null||owner!=null||!primaryIdle)return false;
        owner=candidate;return true;
    }
    static synchronized boolean active(){return owner!=null;}
    static synchronized boolean owns(Object candidate){return candidate!=null&&candidate==owner;}
    static synchronized void release(Object candidate){if(owns(candidate))owner=null;}
}
