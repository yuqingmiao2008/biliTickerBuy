package com.btb.wxdl;

/**
 * ISAAC64 keystream ported from WechatSphDecrypt / wx_channels_download.
 * Used to decrypt the first 128 KiB of WeChat Channels video files.
 */
public final class Isaac64 {

    private long randCnt;
    private final long[] seed = new long[256];
    private final long[] mm = new long[256];
    private long aa;
    private long bb;
    private long cc;

    public Isaac64(long key) {
        randCnt = 255;
        aa = 0;
        bb = 0;
        cc = 0;
        init(key);
    }

    public long next() {
        long result = seed[(int) randCnt];
        if (randCnt == 0) {
            isaac64();
            randCnt = 255;
        } else {
            randCnt--;
        }
        return result;
    }

    private void init(long key) {
        final long golden = 0x9e3779b97f4a7c13L;
        long[] v = new long[]{golden, golden, golden, golden, golden, golden, golden, golden};

        seed[0] = key;
        for (int i = 1; i < 256; i++) {
            seed[i] = 0;
        }

        for (int i = 0; i < 4; i++) {
            mix(v);
        }

        for (int i = 0; i < 256; i += 8) {
            for (int j = 0; j < 8; j++) {
                v[j] += seed[i + j];
            }
            mix(v);
            System.arraycopy(v, 0, mm, i, 8);
        }

        for (int i = 0; i < 256; i += 8) {
            for (int j = 0; j < 8; j++) {
                v[j] += mm[i + j];
            }
            mix(v);
            System.arraycopy(v, 0, mm, i, 8);
        }

        isaac64();
    }

    private void isaac64() {
        cc++;
        bb += cc;

        for (int i = 0; i < 256; i++) {
            switch (i % 4) {
                case 0:
                    aa = ~(aa ^ (aa << 21));
                    break;
                case 1:
                    aa ^= aa >>> 5;
                    break;
                case 2:
                    aa ^= aa << 12;
                    break;
                default:
                    aa ^= aa >>> 33;
                    break;
            }

            aa += mm[(i + 128) & 255];
            long x = mm[i];
            long y = mm[(int) ((x >>> 3) & 255)] + aa + bb;
            mm[i] = y;
            bb = mm[(int) ((y >>> 11) & 255)] + x;
            seed[i] = bb;
        }
    }

    private static void mix(long[] v) {
        long a = v[0], b = v[1], c = v[2], d = v[3], e = v[4], f = v[5], g = v[6], h = v[7];

        a -= e;
        f ^= h >>> 9;
        h += a;
        b -= f;
        g ^= a << 9;
        a += b;
        c -= g;
        h ^= b >>> 23;
        b += c;
        d -= h;
        a ^= c << 15;
        c += d;
        e -= a;
        b ^= d >>> 14;
        d += e;
        f -= b;
        c ^= e << 20;
        e += f;
        g -= c;
        d ^= f >>> 17;
        f += g;
        h -= d;
        e ^= g << 14;
        g += h;

        v[0] = a;
        v[1] = b;
        v[2] = c;
        v[3] = d;
        v[4] = e;
        v[5] = f;
        v[6] = g;
        v[7] = h;
    }

    public static void decrypt(byte[] data, int encLen, long key) {
        if (data == null || data.length == 0) {
            return;
        }
        int limit = Math.min(encLen, data.length);
        Isaac64 ctx = new Isaac64(key);
        for (int i = 0; i < limit; i += 8) {
            long rand = ctx.next();
            for (int j = 0; j < 8; j++) {
                int index = i + j;
                if (index >= limit) {
                    return;
                }
                int shift = 56 - j * 8;
                data[index] ^= (byte) ((rand >>> shift) & 0xFF);
            }
        }
    }
}