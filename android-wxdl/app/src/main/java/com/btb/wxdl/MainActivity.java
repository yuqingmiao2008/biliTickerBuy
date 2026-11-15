package com.btb.wxdl;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.InputType;
import android.view.Gravity;
import android.view.ViewGroup;
import android.webkit.CookieManager;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONObject;

import java.io.File;
import java.util.Locale;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

public class MainActivity extends Activity {

    private static final String YUANBAO = "https://yuanbao.tencent.com/";
    private static final Pattern SPH_LINK =
            Pattern.compile("https://weixin\\.qq\\.com/sph/[A-Za-z0-9_-]+");

    private final Handler handler = new Handler(Looper.getMainLooper());
    private TextView statusText;
    private TextView logText;
    private EditText linkInput;
    private Button parseButton;
    private Button downloadButton;
    private String cookie = "";
    private WxApi.MediaInfo mediaInfo;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        buildUi();
        handleShare(getIntent());
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q
                && checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE)
                != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[]{Manifest.permission.WRITE_EXTERNAL_STORAGE}, 1);
        }
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        handleShare(intent);
    }

    private void handleShare(Intent intent) {
        if (intent == null || !Intent.ACTION_SEND.equals(intent.getAction())) return;
        String text = intent.getStringExtra(Intent.EXTRA_TEXT);
        if (text == null) return;
        Matcher matcher = SPH_LINK.matcher(text);
        if (matcher.find()) {
            linkInput.setText(matcher.group());
            log("已从分享内容提取链接");
        }
    }

    private void buildUi() {
        ScrollView scroll = new ScrollView(this);
        scroll.setBackgroundColor(Color.parseColor("#111111"));

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setPadding(28, 28, 28, 28);
        scroll.addView(root);

        TextView title = new TextView(this);
        title.setText("视频号下载器");
        title.setTextColor(Color.WHITE);
        title.setTextSize(22);
        root.addView(title);

        TextView credit = new TextView(this);
        credit.setText("原作：ltaoo / wx_channels_download（MIT + Commons Clause）\n二创：yuqingmiao2008");
        credit.setTextColor(Color.parseColor("#999999"));
        credit.setTextSize(12);
        credit.setPadding(0, 4, 0, 14);
        root.addView(credit);

        Button login = new Button(this);
        login.setText("登录元宝（抓取 Cookie）");
        login.setAllCaps(false);
        root.addView(login, lp());

        statusText = new TextView(this);
        statusText.setText("未登录元宝。先登录一次，之后解析分享链接都靠这个 Cookie。");
        statusText.setTextColor(Color.parseColor("#ffcc66"));
        statusText.setTextSize(13);
        statusText.setPadding(0, 10, 0, 14);
        root.addView(statusText);

        TextView linkLabel = new TextView(this);
        linkLabel.setText("视频号分享链接");
        linkLabel.setTextColor(Color.WHITE);
        linkLabel.setTextSize(14);
        root.addView(linkLabel);

        linkInput = new EditText(this);
        linkInput.setHint("https://weixin.qq.com/sph/...");
        linkInput.setTextColor(Color.WHITE);
        linkInput.setHintTextColor(Color.parseColor("#777777"));
        linkInput.setInputType(InputType.TYPE_TEXT_VARIATION_URI);
        linkInput.setSingleLine(false);
        root.addView(linkInput, lp());

        LinearLayout buttons = new LinearLayout(this);
        buttons.setOrientation(LinearLayout.HORIZONTAL);
        buttons.setPadding(0, 10, 0, 10);

        parseButton = new Button(this);
        parseButton.setText("解析");
        parseButton.setAllCaps(false);
        buttons.addView(parseButton, weight());

        downloadButton = new Button(this);
        downloadButton.setText("下载并保存");
        downloadButton.setAllCaps(false);
        downloadButton.setEnabled(false);
        buttons.addView(downloadButton, weight());

        root.addView(buttons);

        logText = new TextView(this);
        logText.setTextColor(Color.parseColor("#cccccc"));
        logText.setTextSize(12);
        logText.setPadding(0, 10, 0, 10);
        root.addView(logText);

        setContentView(scroll);

        login.setOnClickListener(v -> openLogin());
        parseButton.setOnClickListener(v -> doParse());
        downloadButton.setOnClickListener(v -> doDownload());
    }

    private LinearLayout.LayoutParams lp() {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        params.topMargin = 8;
        return params;
    }

    private LinearLayout.LayoutParams weight() {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        params.rightMargin = 8;
        return params;
    }

    private void openLogin() {
        WebView web = new WebView(this);
        WebSettings settings = web.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setJavaScriptCanOpenWindowsAutomatically(true);
        settings.setUserAgentString(
                "Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 "
                        + "(KHTML, like Gecko) Chrome/120.0 Mobile Safari/537.36");
        CookieManager.getInstance().setAcceptCookie(true);
        CookieManager.getInstance().setAcceptThirdPartyCookies(web, true);
        web.setWebViewClient(new WebViewClient());
        web.loadUrl(YUANBAO);

        AlertDialog dialog = new AlertDialog.Builder(this)
                .setTitle("登录元宝")
                .setView(web)
                .setNegativeButton("取消", null)
                .setPositiveButton("已登录，读取 Cookie", null)
                .create();
        dialog.setOnShowListener(ignored -> dialog.getButton(AlertDialog.BUTTON_POSITIVE)
                .setOnClickListener(v -> {
                    CookieManager.getInstance().flush();
                    String value = CookieManager.getInstance().getCookie(YUANBAO);
                    if (value == null || value.trim().isEmpty()) {
                        Toast.makeText(this, "还没拿到 Cookie，请完成登录后再点", Toast.LENGTH_LONG).show();
                        return;
                    }
                    cookie = value;
                    statusText.setText("已获取元宝 Cookie，长度 " + cookie.length());
                    log("Cookie 已就绪");
                    dialog.dismiss();
                }));
        dialog.show();
    }

    private void doParse() {
        String link = linkInput.getText().toString().trim();
        Matcher matcher = SPH_LINK.matcher(link);
        if (matcher.find()) {
            link = matcher.group();
            linkInput.setText(link);
        } else {
            toast("链接格式不对，应形如 https://weixin.qq.com/sph/xxxx");
            return;
        }
        if (cookie.isEmpty()) {
            toast("先登录元宝抓 Cookie");
            return;
        }
        final String shareUrl = link;
        setBusy(true);
        log("开始解析…");
        new Thread(() -> {
            try {
                JSONObject feed = WxApi.parseShare(shareUrl, cookie);
                WxApi.writeDebug(this, feed);
                WxApi.MediaInfo info = WxApi.extract(feed);
                handler.post(() -> {
                    mediaInfo = info;
                    statusText.setText("解析成功：" + safe(info.title) + " · " + safe(info.author));
                    String keyState = info.decodeKey.isEmpty() ? "无解密 key" : ("key=" + info.decodeKey);
                    log("标题：" + safe(info.title));
                    log("作者：" + safe(info.author));
                    log("视频地址：" + (info.videoUrl.isEmpty() ? "未找到" : info.videoUrl));
                    log(keyState);
                    downloadButton.setEnabled(!info.videoUrl.isEmpty());
                    setBusy(false);
                });
            } catch (Exception exc) {
                handler.post(() -> {
                    statusText.setText("解析失败：" + exc.getMessage());
                    log("解析失败：" + exc);
                    setBusy(false);
                });
            }
        }).start();
    }

    private void doDownload() {
        if (mediaInfo == null || mediaInfo.videoUrl.isEmpty()) {
            toast("先成功解析出视频地址");
            return;
        }
        setBusy(true);
        log("开始下载…");
        new Thread(() -> {
            try {
                File file = WxApi.download(this, mediaInfo, (done, total) -> {
                    if (total > 0) {
                        int percent = (int) (done * 100 / total);
                        if (percent % 10 == 0) {
                            handler.post(() -> log(String.format(Locale.US,
                                    "下载 %d%%（%d/%d）", percent, done, total)));
                        }
                    }
                });
                Uri saved = WxApi.saveToGallery(this, file, mediaInfo.title);
                //noinspection ResultOfMethodCallIgnored
                file.delete();
                handler.post(() -> {
                    statusText.setText("已保存到相册：Movies/视频号下载");
                    log("保存成功：" + saved);
                    Toast.makeText(this, "已保存到 Movies/视频号下载", Toast.LENGTH_LONG).show();
                    setBusy(false);
                });
            } catch (Exception exc) {
                handler.post(() -> {
                    statusText.setText("下载失败：" + exc.getMessage());
                    log("下载失败：" + exc);
                    setBusy(false);
                });
            }
        }).start();
    }

    private void setBusy(boolean busy) {
        parseButton.setEnabled(!busy);
        downloadButton.setEnabled(!busy && mediaInfo != null && !mediaInfo.videoUrl.isEmpty());
    }

    private void log(String line) {
        String old = logText.getText().toString();
        logText.setText(old + line + "\n");
        logText.post(() -> {
            ViewGroup parent = (ViewGroup) logText.getParent();
            parent.scrollTo(0, parent.getHeight());
        });
    }

    private void toast(String text) {
        Toast.makeText(this, text, Toast.LENGTH_SHORT).show();
    }

    private static String safe(String value) {
        return value == null ? "" : value.trim();
    }
}