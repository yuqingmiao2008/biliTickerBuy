package com.btb.rust;

public final class BtbNative {
    static {
        System.loadLibrary("btb_core");
    }

    private BtbNative() {}

    public static native int startServer(String dataDir);

    public static native void stopServer();

    public static native int getPort();
}
