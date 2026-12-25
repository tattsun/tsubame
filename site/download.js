/* The download buttons: on Windows and on a Mac, the button downloads
   that system's installer at once (docs/site.md).

   The page works without this script: each button opens the release on
   GitHub. The script only rearranges what is already on the page. It holds
   no address, file name or version: the button takes the link of the
   system's line in the list below it, and its words from the button's own
   data-windows or data-mac. Without such a line (the page links no
   release's files) it changes nothing. It reads what the browser says
   about the system it runs on, keeps nothing and sends nothing (the page's
   Content-Security-Policy refuses a request to anywhere). */
(function () {
  "use strict";

  // "windows", "mac", or null when it is neither or cannot be told.
  function system() {
    var hints = navigator.userAgentData;
    if (hints && hints.platform) {
      if (hints.platform === "Windows") return "windows";
      if (hints.platform === "macOS") return "mac";
      return null;
    }
    var agent = navigator.userAgent || "";
    // Phones and tablets first: an iPhone says "like Mac OS X", and
    // Windows phones say "Windows NT" with "Mobile".
    if (/iPhone|iPad|iPod|Android|Mobile|Xbox/.test(agent)) return null;
    if (/Windows NT/.test(agent)) return "windows";
    // An iPad asks for pages as a Mac does; a Mac has no touch screen.
    if (/Macintosh/.test(agent)) return navigator.maxTouchPoints > 1 ? null : "mac";
    return null;
  }

  function choose(block, chosen) {
    var button = block.querySelector(".download");
    var words = block.querySelector(".download-sub");
    var about = block.querySelector(".get-chosen");
    var item = block.querySelector('.get-links li[data-system="' + chosen + '"]');
    var link = item && item.querySelector("a[href]");
    if (!button || !words || !about || !link || !words.getAttribute("data-" + chosen)) return;

    button.href = link.href;
    words.textContent = words.getAttribute("data-" + chosen);
    // What the button now downloads goes right under it, without its
    // link (the button is that link); the other lines stay as they are.
    item.removeChild(link);
    while (item.firstChild) about.appendChild(item.firstChild);
    item.parentNode.removeChild(item);
    about.hidden = false;
    var any = block.querySelectorAll(".get-any");
    for (var i = 0; i < any.length; i++) any[i].hidden = true;
    block.setAttribute("data-system", chosen);
  }

  var chosen = system();
  if (!chosen) return;
  var blocks = document.querySelectorAll(".get");
  for (var i = 0; i < blocks.length; i++) choose(blocks[i], chosen);
})();
