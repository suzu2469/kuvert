// State specimens for the design mock, built from the same markup as index.html.
(function () {
  "use strict";

  var UI = window.KuvertUI;
  var ic = UI.ic, esc = UI.esc;
  var S = window.KUVERT_SAMPLE;
  var mail = S.items.filter(function (it) { return it.id === "gm-meeting"; })[0];
  var review = S.items.filter(function (it) { return it.id === "gh-142"; })[0];

  function skeleton() {
    var rows = "";
    for (var i = 0; i < 5; i++) {
      rows += '<li class="tone-list-cell row skel-row"><span class="tone-skeleton skel-icon" data-variant="circle"></span><span class="row__main skel-lines"><span class="tone-skeleton skel-line"></span><span class="tone-skeleton skel-line skel-line--short"></span></span></li>';
    }
    return '<ul class="list" aria-busy="true" aria-label="読み込み中">' + rows + "</ul>";
  }

  function confirmBox() {
    return '<div class="dialog-specimen" role="group" aria-labelledby="spec-confirm"><div class="dialog__form">' +
      '<h3 class="tone-dialog-title dialog__title" id="spec-confirm">' + esc(mail.confirm.title) + "</h3>" +
      '<dl class="tone-descriptions">' + mail.confirm.rows.map(function (r) { return "<dt>" + esc(r[0]) + "</dt><dd>" + esc(r[1]) + "</dd>"; }).join("") + "</dl>" +
      '<div class="confirm__text">' + esc(mail.draft) + "</div>" +
      '<div class="dialog__foot"><button class="tone-btn" type="button" data-variant="secondary">キャンセル</button><button class="tone-btn" type="button" data-variant="primary">送信する</button></div></div></div>';
  }

  function failed() {
    return '<div class="tone-toast toast" data-mounted="true" role="status">' +
      '<span class="toast__text"><span class="toast__verb">返信</span> · 送れませんでした <span class="toast__left">下書きは残っています</span></span>' +
      '<button class="tone-btn" type="button" data-variant="secondary" data-size="sm">' + ic("refresh") + "<span>再試行</span></button></div>";
  }

  function fetchError() {
    return UI.bannerHTML({ id: "linear", since: "2026-12-15T14:52:00+09:00", error: "認証の期限切れ" });
  }

  function draftVsFinal() {
    return '<div class="pair">' +
      '<section class="compose"><div class="compose__head"><h3 class="block__title">返信</h3><span class="tone-badge" data-tone="neutral">下書き</span><span class="compose__meta">編集 12 文字</span></div>' +
      '<textarea class="tone-input" rows="7" aria-label="下書き">' + esc(mail.draft) + "</textarea></section>" +
      '<section class="compose"><div class="compose__head"><h3 class="block__title">確定した本文</h3><span class="tone-badge" data-tone="neutral">' + ic("check") + '確定</span><span class="compose__meta">15:02</span></div>' +
      '<p class="text quote">' + esc(mail.draft) + "</p></section></div>";
  }

  function reauth() {
    return '<div class="tone-settings-group"><div class="tone-settings-row"><div class="settings-row__lead">' + ic("linear") +
      '<div class="settings-row__text"><span class="settings-row__name">Linear</span><span class="settings-row__via">ポーリング · 60 秒</span></div></div>' +
      '<div class="settings-row__end"><span class="conn" data-state="auth">' + ic("alert") + '再認証が必要</span><button class="tone-btn" type="button" data-variant="secondary" data-size="sm">再接続</button></div></div></div>';
  }

  var specimens = [
    ["読み込み中", skeleton()],
    ["受信箱ゼロ", '<div class="spec-center">' + UI.zeroHTML(9) + "</div>"],
    ["取得できない", fetchError()],
    ["送る前の確認", confirmBox()],
    ["取り消しの猶予", '<div class="spec-toast">' + UI.toastHTML({ verb: "承認", target: review.ref }, 8) + "</div>"],
    ["送れなかった", '<div class="spec-toast">' + failed() + "</div>"],
    ["下書きと確定した本文", draftVsFinal()],
    ["再認証が必要", reauth()]
  ];

  document.querySelector("[data-specimens]").innerHTML = specimens.map(function (s, i) {
    return '<section class="specimen" aria-labelledby="spec-' + i + '"><h2 class="section__title" id="spec-' + i + '">' + esc(s[0]) + '</h2><div class="specimen__stage">' + s[1] + "</div></section>";
  }).join("");

  function paintTheme() {
    var dark = document.documentElement.classList.contains("dark");
    var b = document.querySelector("[data-theme-toggle]");
    b.innerHTML = ic(dark ? "sun" : "moon");
    b.setAttribute("aria-pressed", String(dark));
  }
  document.querySelector("[data-theme-toggle]").addEventListener("click", function () {
    var dark = !document.documentElement.classList.contains("dark");
    document.documentElement.classList.toggle("dark", dark);
    try { localStorage.setItem("kuvert-theme", dark ? "dark" : "light"); } catch (e) { /* storage blocked */ }
    paintTheme();
  });
  paintTheme();
})();
