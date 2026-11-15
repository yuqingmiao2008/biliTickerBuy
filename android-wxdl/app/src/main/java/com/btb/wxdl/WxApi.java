package com.btb.wxdl;

import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.media.MediaScannerConnection;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.provider.MediaStore;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.io.RandomAccessFile;
import java.net.HttpURLConnection;
import java.net.URL;
import java.net.URLEncoder;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.Iterator;
import java.util.List;
import java.util.Map;

public final class WxApi {

    private static final String UA =
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 "
                    + "(KHTML, like Gecko) Chrome/148.0.0.0 Safari/537.36";
    private static final int ENC_LIMIT = 131072;

    private WxApi() {
    }

    public static final class MediaInfo {
        public String title = "";
        public String author = "";
        public String description = "";
        public String coverUrl = "";
        public String videoUrl = "";
        public String decodeKey = "";
        public long fileSize = 0;
        public JSONObject raw = new JSONObject();
    }

    public static JSONObject parseShare(String shareUrl, String cookie) throws Exception {
        JSONObject body = new JSONObject();
        body.put("type", "video_channel_url");
        body.put("url", shareUrl);
        body.put("scene", 1);

        JSONObject parseResult = postJson(
                "https://yuanbao.tencent.com/api/weixin/get_parse_result",
                body,
                cookie,
                "https://yuanbao.tencent.com",
                "https://yuanbao.tencent.com/chat/",
                yuanbaoHeaders());
        JSONObject data = parseResult.optJSONObject("data");
        if (data == null) {
            throw new IllegalStateException("元宝没有返回 data：" + parseResult);
        }
        String playableUrl = data.optString("playable_url", "");
        if (playableUrl.isEmpty()) {
            throw new IllegalStateException("元宝没有返回 playable_url：" + parseResult);
        }

        Uri uri = Uri.parse(playableUrl);
        String token = uri.getQueryParameter("token");
        String eid = uri.getQueryParameter("eid");
        if (token == null) token = "";
        if (eid == null) eid = "";

        JSONObject feedBody = new JSONObject();
        JSONObject baseReq = new JSONObject();
        baseReq.put("generalToken", token);
        feedBody.put("baseReq", baseReq);
        feedBody.put("exportId", eid);

        String rid = Long.toHexString(System.currentTimeMillis() / 1000) + "-" + randomHex(8);
        String pageUrl = URLEncoder.encode(
                "https://channels.weixin.qq.com/finder-preview/pages/feed", "UTF-8");
        String feedUrl = "https://channels.weixin.qq.com/finder-preview/api/feed/get_feed_info"
                + "?_rid=" + rid + "&_pageUrl=" + pageUrl;
        String referer = "https://channels.weixin.qq.com/finder-preview/pages/feed"
                + "?entry_card_type=48&comment_scene=39&appid=0"
                + "&token=" + URLEncoder.encode(token, "UTF-8")
                + "&entry_scene=0&eid=" + URLEncoder.encode(eid, "UTF-8");

        JSONObject feed = postJson(
                feedUrl, feedBody, "", "https://channels.weixin.qq.com", referer, null);
        feed.put("_playable_url", playableUrl);
        feed.put("_share_url", shareUrl);
        return feed;
    }

    public static MediaInfo extract(JSONObject feed) {
        MediaInfo info = new MediaInfo();
        info.raw = feed;
        JSONObject data = feed.optJSONObject("data");
        if (data != null) {
            JSONObject author = data.optJSONObject("authorInfo");
            if (author != null) {
                info.author = author.optString("nickname", "");
            }
            JSONObject feedInfo = data.optJSONObject("feedInfo");
            if (feedInfo != null) {
                info.description = feedInfo.optString("description", "");
                info.coverUrl = feedInfo.optString("coverUrl", "");
                info.title = firstLine(info.description);
            }
            JSONObject errMsg = data.optJSONObject("errMsg");
            if (errMsg != null && errMsg.optString("title", "").length() > 0) {
                info.title = errMsg.optString("title");
            }
            if (info.title.isEmpty()) {
                info.title = data.optString("title", "");
            }
        }

        List<JSONObject> specs = new ArrayList<>();
        List<String> urls = new ArrayList<>();
        List<String> keys = new ArrayList<>();
        walk(feed, "", specs, urls, keys);

        JSONObject best = null;
        long bestScore = -1;
        for (JSONObject spec : specs) {
            String url = spec.optString("url", spec.optString("videoUrl", ""));
            if (url.isEmpty()) continue;
            long width = spec.optLong("width", 0);
            long height = spec.optLong("height", 0);
            long score = width * height;
            if (score == 0) {
                score = spec.optLong("fileSize", spec.optLong("file_size", 0));
            }
            if (score > bestScore) {
                bestScore = score;
                best = spec;
            }
        }
        if (best != null) {
            info.videoUrl = best.optString("url", best.optString("videoUrl", ""));
            info.fileSize = best.optLong("fileSize", best.optLong("file_size", 0));
            JSONObject extra = best.optJSONObject("extra");
            if (extra != null && info.decodeKey.isEmpty()) {
                info.decodeKey = extra.optString("decode_key", "");
            }
        }
        if (info.videoUrl.isEmpty()) {
            for (String url : urls) {
                if (url.contains("finder.video.qq.com") || url.contains(".mp4")) {
                    info.videoUrl = url;
                    break;
                }
            }
        }
        if (info.decodeKey.isEmpty()) {
            for (String key : keys) {
                if (key != null && key.matches("\\d{6,20}")) {
                    info.decodeKey = key;
                    break;
                }
            }
        }
        if (info.title.isEmpty()) {
            info.title = "视频号视频";
        }
        return info;
    }

    private static void walk(Object node, String key, List<JSONObject> specs,
                             List<String> urls, List<String> keys) {
        if (node instanceof JSONObject) {
            JSONObject obj = (JSONObject) node;
            if ("spec".equals(key)) {
                specs.add(obj);
            }
            Iterator<String> it = obj.keys();
            while (it.hasNext()) {
                String childKey = it.next();
                Object value = obj.opt(childKey);
                if (value instanceof String) {
                    String text = (String) value;
                    if (childKey.toLowerCase().contains("decode")
                            && childKey.toLowerCase().contains("key")) {
                        keys.add(text);
                    }
                    if (text.startsWith("http")
                            && (text.contains("finder.video.qq.com")
                            || text.contains(".mp4")
                            || text.contains("stodownload"))) {
                        urls.add(text);
                    }
                    if (childKey.toLowerCase().contains("decode")
                            && childKey.toLowerCase().contains("key")) {
                        keys.add(text);
                    }
                } else if (childKey.equalsIgnoreCase("spec") && value instanceof JSONArray) {
                    JSONArray array = (JSONArray) value;
                    for (int i = 0; i < array.length(); i++) {
                        Object item = array.opt(i);
                        if (item instanceof JSONObject) {
                            specs.add((JSONObject) item);
                            walk(item, childKey, specs, urls, keys);
                        }
                    }
                } else {
                    walk(value, childKey, specs, urls, keys);
                }
            }
        } else if (node instanceof JSONArray) {
            JSONArray array = (JSONArray) node;
            for (int i = 0; i < array.length(); i++) {
                walk(array.opt(i), key, specs, urls, keys);
            }
        }
    }

    public static File download(Context context, MediaInfo info,
                                Progress progress) throws Exception {
        if (info.videoUrl.isEmpty()) {
            throw new IllegalStateException("没有解析到视频地址");
        }
        File temp = new File(context.getCacheDir(), "wxdl_" + System.currentTimeMillis() + ".mp4");
        HttpURLConnection conn = (HttpURLConnection) new URL(info.videoUrl).openConnection();
        conn.setRequestProperty("User-Agent", UA);
        conn.setConnectTimeout(20000);
        conn.setReadTimeout(30000);
        conn.connect();
        int code = conn.getResponseCode();
        if (code < 200 || code >= 400) {
            throw new IllegalStateException("视频下载失败 HTTP " + code);
        }
        long total = conn.getContentLengthLong();
        try (InputStream in = conn.getInputStream();
             OutputStream out = new FileOutputStream(temp)) {
            byte[] buffer = new byte[64 * 1024];
            long done = 0;
            int read;
            while ((read = in.read(buffer)) > 0) {
                out.write(buffer, 0, read);
                done += read;
                if (progress != null) {
                    progress.onProgress(done, total);
                }
            }
        } finally {
            conn.disconnect();
        }

        if (!info.decodeKey.isEmpty()) {
            long key = Long.parseUnsignedLong(info.decodeKey.trim());
            try (RandomAccessFile raf = new RandomAccessFile(temp, "rw")) {
                int length = (int) Math.min(ENC_LIMIT, raf.length());
                byte[] head = new byte[length];
                raf.seek(0);
                raf.readFully(head);
                Isaac64.decrypt(head, length, key);
                raf.seek(0);
                raf.write(head);
            }
        }
        return temp;
    }

    public static Uri saveToGallery(Context context, File file, String title) throws Exception {
        String safeTitle = title.replaceAll("[\\\\/:*?\"<>|]", "_");
        if (safeTitle.length() > 80) safeTitle = safeTitle.substring(0, 80);
        String fileName = safeTitle + ".mp4";

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            ContentResolver resolver = context.getContentResolver();
            ContentValues values = new ContentValues();
            values.put(MediaStore.Video.Media.DISPLAY_NAME, fileName);
            values.put(MediaStore.Video.Media.MIME_TYPE, "video/mp4");
            values.put(MediaStore.Video.Media.RELATIVE_PATH,
                    Environment.DIRECTORY_MOVIES + "/视频号下载");
            values.put(MediaStore.Video.Media.IS_PENDING, 1);
            Uri uri = resolver.insert(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, values);
            if (uri == null) throw new IllegalStateException("无法创建媒体库条目");
            try (OutputStream out = resolver.openOutputStream(uri);
                 InputStream in = new FileInputStream(file)) {
                if (out == null) throw new IllegalStateException("无法写入媒体库");
                byte[] buffer = new byte[64 * 1024];
                int read;
                while ((read = in.read(buffer)) > 0) {
                    out.write(buffer, 0, read);
                }
            }
            values.clear();
            values.put(MediaStore.Video.Media.IS_PENDING, 0);
            resolver.update(uri, values, null, null);
            return uri;
        }

        File dir = new File(
                Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_MOVIES),
                "视频号下载");
        if (!dir.exists() && !dir.mkdirs()) {
            throw new IllegalStateException("无法创建目录 " + dir);
        }
        File target = new File(dir, fileName);
        try (InputStream in = new FileInputStream(file);
             OutputStream out = new FileOutputStream(target)) {
            byte[] buffer = new byte[64 * 1024];
            int read;
            while ((read = in.read(buffer)) > 0) {
                out.write(buffer, 0, read);
            }
        }
        MediaScannerConnection.scanFile(
                context, new String[]{target.getAbsolutePath()}, null, null);
        return Uri.fromFile(target);
    }

    public static void writeDebug(Context context, JSONObject json) {
        try {
            File dir = context.getExternalFilesDir(null);
            if (dir == null) return;
            File file = new File(dir, "wxdl_debug.json");
            try (FileOutputStream out = new FileOutputStream(file)) {
                out.write(json.toString(2).getBytes(StandardCharsets.UTF_8));
            }
        } catch (Exception ignored) {
        }
    }

    private static Map<String, String> yuanbaoHeaders() {
        Map<String, String> headers = new HashMap<>();
        headers.put("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8");
        headers.put("sec-ch-ua",
                "\"Chromium\";v=\"148\", \"Google Chrome\";v=\"148\", \"Not/A)Brand\";v=\"99\"");
        headers.put("sec-ch-ua-mobile", "?0");
        headers.put("sec-ch-ua-platform", "\"macOS\"");
        headers.put("Sec-Fetch-Dest", "empty");
        headers.put("Sec-Fetch-Mode", "cors");
        headers.put("Sec-Fetch-Site", "same-origin");
        headers.put("t-userid", "b9575f6b0a8c4a55a08096904a5ef20a");
        headers.put("x-agentid", "naQivTmsDa/cf4d0079-ed1b-4c55-a3f3-2ca1379727d1");
        headers.put("x-commit-tag", "72282a0d");
        headers.put("x-device-id", "1921b001708100d7fa31002b9646bd0cc15a3e2e1f");
        headers.put("x-hy106", "");
        headers.put("x-hy92", "e963067ffa31002b9646bd0c03000008b1951a");
        headers.put("x-hy93", "1921b001708100d7fa31002b9646bd0cc15a3e2e1f");
        headers.put("x-id", "b9575f6b0a8c4a55a08096904a5ef20a");
        headers.put("x-instance-id", "5");
        headers.put("x-language", "zh-CN");
        headers.put("x-os_version", "Mac OS(10.15.7)-Blink");
        headers.put("x-platform", "mac");
        headers.put("x-requested-with", "XMLHttpRequest");
        headers.put("x-source", "web");
        headers.put("x-web-third-source", "main");
        headers.put("x-webdriver", "0");
        headers.put("x-webversion", "2.69.0");
        headers.put("x-ybuitest", "0");
        return headers;
    }

    private static JSONObject postJson(String url, JSONObject body, String cookie,
                                       String origin, String referer,
                                       Map<String, String> extraHeaders) throws Exception {
        HttpURLConnection conn = (HttpURLConnection) new URL(url).openConnection();
        conn.setRequestMethod("POST");
        conn.setDoOutput(true);
        conn.setConnectTimeout(20000);
        conn.setReadTimeout(30000);
        conn.setRequestProperty("Content-Type", "application/json");
        conn.setRequestProperty("Accept", "application/json, text/plain, */*");
        conn.setRequestProperty("Origin", origin);
        conn.setRequestProperty("Referer", referer);
        conn.setRequestProperty("User-Agent", UA);
        if (cookie != null && !cookie.trim().isEmpty()) {
            conn.setRequestProperty("Cookie", cookie.trim());
        }
        if (extraHeaders != null) {
            for (Map.Entry<String, String> entry : extraHeaders.entrySet()) {
                conn.setRequestProperty(entry.getKey(), entry.getValue());
            }
        }
        try (OutputStream out = conn.getOutputStream()) {
            out.write(body.toString().getBytes(StandardCharsets.UTF_8));
        }
        int code = conn.getResponseCode();
        InputStream stream = code >= 400 ? conn.getErrorStream() : conn.getInputStream();
        ByteArrayOutputStream buffer = new ByteArrayOutputStream();
        if (stream != null) {
            byte[] chunk = new byte[8192];
            int read;
            while ((read = stream.read(chunk)) > 0) {
                buffer.write(chunk, 0, read);
            }
            stream.close();
        }
        conn.disconnect();
        String text = buffer.toString("UTF-8");
        if (code >= 400) {
            throw new IllegalStateException("接口返回 HTTP " + code + "：" + text);
        }
        return new JSONObject(text);
    }

    private static String randomHex(int bytes) {
        SecureRandom random = new SecureRandom();
        StringBuilder builder = new StringBuilder();
        for (int i = 0; i < bytes; i++) {
            builder.append(String.format("%02x", random.nextInt(256)));
        }
        return builder.toString();
    }

    private static String firstLine(String text) {
        if (text == null) return "";
        int index = text.indexOf('\n');
        String line = index >= 0 ? text.substring(0, index) : text;
        return line.trim();
    }

    public interface Progress {
        void onProgress(long done, long total);
    }
}