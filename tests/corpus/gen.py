#!/usr/bin/env python3
"""Builds the Pastel edge-case PDF corpus. Usage: python3 gen.py OUTDIR
Needs: PyMuPDF (pymupdf), reportlab, google-chrome (for shaped multilingual text; optional).
Everything else is written as raw PDF bytes, so the corpus is reproducible on any OS."""
import os, sys, subprocess, shutil, zlib
import pymupdf
from reportlab.pdfgen import canvas
from reportlab.lib.pagesizes import letter

OUT = sys.argv[1]
os.makedirs(OUT, exist_ok=True)
P = lambda n: os.path.join(OUT, n)
LOREM = ("The quick brown fox jumps over the lazy dog. Pastel edge case corpus. "
         "Searching for typos: recieve, seperate, definately, accommodate. ")


def raw_pdf(objs, root=1, extra_trailer=""):
    """objs: list of bytes/str bodies for objects 1..n. Returns a valid PDF with a correct xref."""
    out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
    offs = []
    for i, body in enumerate(objs, 1):
        if isinstance(body, str):
            body = body.encode("latin-1")
        offs.append(len(out))
        out += b"%d 0 obj\n" % i + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
    for o in offs:
        out += b"%010d 00000 n \n" % o
    out += ("trailer\n<< /Size %d /Root %d 0 R %s>>\nstartxref\n%d\n%%%%EOF\n"
            % (len(objs) + 1, root, extra_trailer, xref)).encode()
    return bytes(out)


def stream(content, extra=""):
    if isinstance(content, str):
        content = content.encode("latin-1")
    return b"<< /Length %d %s>>\nstream\n" % (len(content), extra.encode()) + content + b"\nendstream"


def text_page_content(lines, x=72, y=720, size=14):
    s = "BT /F1 %d Tf %d %d Td %d TL\n" % (size, x, y, size + 4)
    for l in lines:
        s += "(%s) Tj T*\n" % l.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")
    return s + "ET\n"


def basic_doc(n=3, title="Basic"):
    doc = pymupdf.open()
    for i in range(n):
        pg = doc.new_page()
        pg.insert_text((72, 72), f"{title} page {i + 1}", fontsize=20)
        pg.insert_textbox(pymupdf.Rect(72, 100, 540, 700), LOREM * 8, fontsize=11)
    return doc


# ---------------------------------------------------------------- 1 passwords
d = basic_doc(3, "User password")
d.save(P("pw_user.pdf"), encryption=pymupdf.PDF_ENCRYPT_AES_256, user_pw="user123", owner_pw="owner456",
       permissions=pymupdf.PDF_PERM_PRINT)
d = basic_doc(3, "Owner password only")
d.save(P("pw_owner_only.pdf"), encryption=pymupdf.PDF_ENCRYPT_AES_128, owner_pw="owner456", user_pw="",
       permissions=pymupdf.PDF_PERM_PRINT)  # no modify / annotate / copy
d = basic_doc(2, "RC4 user password")
d.save(P("pw_user_rc4.pdf"), encryption=pymupdf.PDF_ENCRYPT_RC4_128, user_pw="a", owner_pw="b")

# ---------------------------------------------------------------- 2 corrupt
good = basic_doc(10, "Truncated").tobytes(garbage=0, deflate=False)
open(P("corrupt_truncated.pdf"), "wb").write(good[: int(len(good) * 0.55)])
fine = raw_pdf([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
    stream(text_page_content(["Garbage xref: offsets are all wrong", LOREM[:60]])),
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
])
i = fine.index(b"xref\n")
bad = fine[:i] + b"xref\n0 6\n" + b"".join(b"%010d 00000 n \n" % (j * 7919) for j in range(6)) \
      + fine[fine.index(b"trailer"):].replace(b"startxref\n%d" % i, b"startxref\n99999999")
open(P("corrupt_xref.pdf"), "wb").write(bad)
open(P("corrupt_garbage_xref_text.pdf"), "wb").write(fine[:i] + b"xref\nTHIS IS NOT AN XREF \x00\xff\xfe" * 40)
open(P("not_a_pdf.pdf"), "wb").write(b"\x89PNG\r\n\x1a\n" + os.urandom(4096))
open(P("not_a_pdf_text.pdf"), "w").write("Hello, I am a text file pretending to be a PDF.\n" * 50)
open(P("empty.pdf"), "wb").close()
open(P("header_only.pdf"), "wb").write(b"%PDF-1.7\n%%EOF\n")
# page tree with a cycle (Kids points back to the Pages node) and /Count lying about 1e9 pages
open(P("corrupt_page_tree_cycle.pdf"), "wb").write(raw_pdf([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R 2 0 R] /Count 1000000000 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
    stream(text_page_content(["Page tree with a cycle and a lying /Count"])),
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
]))
# a content stream that claims to be huge / decompression bomb (zlib of 200 MB zeros)
bomb = zlib.compress(b"0 0 m\n" * (40 * 1024 * 1024 // 6), 9)
open(P("zip_bomb_stream.pdf"), "wb").write(raw_pdf([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>",
    stream(bomb, "/Filter /FlateDecode "),
]))

# ---------------------------------------------------------------- 3 1500 pages
c = canvas.Canvas(P("pages_1500.pdf"), pagesize=letter)
c.setTitle("1500 pages")
for i in range(1500):
    c.setFont("Helvetica-Bold", 28)
    c.drawString(72, 700, f"Page {i + 1} of 1500")
    c.setFont("Helvetica", 11)
    y = 660
    for k in range(30):
        c.drawString(72, y, f"line {k} on page {i + 1}: " + LOREM[: 70])
        y -= 18
    if i % 100 == 0:
        c.bookmarkPage(f"p{i}")
        c.addOutlineEntry(f"Section at page {i + 1}", f"p{i}", level=0)
    c.showPage()
c.save()

# ---------------------------------------------------------------- 4 extreme sizes
def sized(name, sizes):
    doc = pymupdf.open()
    for (w, h, rot) in sizes:
        pg = doc.new_page(width=w, height=h)
        fs = max(min(w, h) / 12, 0.5)
        if w > 20 and h > 20:
            pg.insert_text((min(10, w / 10), min(h / 2, 40 + fs)), f"{w:g}x{h:g} rot {rot} findme", fontsize=min(fs, 400))
            pg.draw_rect(pymupdf.Rect(1, 1, w - 1, h - 1), color=(1, 0, 0), width=max(1, min(w, h) / 200))
            pg.draw_line((0, 0), (w, h), color=(0, 0, 1), width=max(1, min(w, h) / 200))
        else:
            pg.draw_rect(pg.rect, color=(1, 0, 0), fill=(1, 0, 0))
        if rot:
            pg.set_rotation(rot)
    doc.save(P(name))

sized("huge_200in.pdf", [(14400, 14400, 0)])
sized("tiny_1pt.pdf", [(1, 1, 0), (1, 1, 0), (3, 3, 0)])
sized("panorama_wide.pdf", [(14400, 200, 0), (14400, 72, 0)])
sized("tall_skinny.pdf", [(72, 14400, 0), (3, 14400, 0)])
sized("mixed_sizes_rotate.pdf", [(612, 792, 0), (612, 792, 90), (612, 792, 180), (612, 792, 270),
                                 (1224, 792, 0), (300, 1200, 90), (14400, 300, 0), (1, 1, 0), (595, 842, 0),
                                 (2000, 2000, 270)])
# non-standard /Rotate values and odd boxes (raw: PyMuPDF refuses them)
pages = []
objs = ["<< /Type /Catalog /Pages 2 0 R >>", None, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"]
specs = [("/Rotate 45", "[0 0 612 792]", "Rotate 45 (invalid) findme"),
         ("/Rotate -90", "[0 0 612 792]", "Rotate -90 findme"),
         ("/Rotate 450", "[0 0 612 792]", "Rotate 450 findme"),
         ("", "[612 792 0 0]", "Inverted MediaBox findme"),
         ("", "[-300 -400 312 392]", "Negative-origin MediaBox findme"),
         ("/CropBox [100 100 400 500]", "[0 0 612 792]", "CropBox smaller findme"),
         ("/UserUnit 10", "[0 0 1440 1440]", "UserUnit 10 (14400in) findme"),
         ("", "[0 0 0 0]", "Zero MediaBox"),
         ("", "[0 0 612 792]", "Normal last page findme")]
kids = []
for extra, mb, label in specs:
    pi = len(objs) + 1
    ci = pi + 1
    objs.append(f"<< /Type /Page /Parent 2 0 R /MediaBox {mb} {extra} /Contents {ci} 0 R /Resources << /Font << /F1 3 0 R >> >> >>")
    x0 = -250 if "Negative" in label else 72
    objs.append(stream(text_page_content([label, LOREM[:60]], x=x0 + 30 if x0 < 0 else 120, y=300 if x0 < 0 else 400)))
    kids.append(f"{pi} 0 R")
objs[1] = f"<< /Type /Pages /Kids [{' '.join(kids)}] /Count {len(kids)} >>"
open(P("odd_rotate_boxes.pdf"), "wb").write(raw_pdf(objs))

# ---------------------------------------------------------------- 5 scanned (image only)
src = basic_doc(4, "Scanned")
scan = pymupdf.open()
for pg in src:
    pix = pg.get_pixmap(dpi=150, colorspace=pymupdf.csGRAY)
    np_ = scan.new_page(width=pg.rect.width, height=pg.rect.height)
    np_.insert_image(np_.rect, pixmap=pix)
scan.save(P("scanned_image_only.pdf"), deflate=True)

# ---------------------------------------------------------------- 6 AcroForm
doc = pymupdf.open()
pg = doc.new_page()
pg.insert_text((72, 60), "AcroForm fields: findme", fontsize=16)
def widget(kind, name, rect, **kw):
    w = pymupdf.Widget()
    w.field_type = kind
    w.field_name = name
    w.rect = pymupdf.Rect(*rect)
    for k, v in kw.items():
        setattr(w, k, v)
    pg.add_widget(w)
widget(pymupdf.PDF_WIDGET_TYPE_TEXT, "name", (72, 80, 300, 100), field_value="Prefilled text value")
widget(pymupdf.PDF_WIDGET_TYPE_TEXT, "multi", (72, 110, 300, 180), field_value="Line 1\nLine 2",
       field_flags=pymupdf.PDF_TX_FIELD_IS_MULTILINE)
widget(pymupdf.PDF_WIDGET_TYPE_CHECKBOX, "agree", (72, 190, 90, 208), field_value=True)
widget(pymupdf.PDF_WIDGET_TYPE_COMBOBOX, "pick", (72, 220, 250, 240), choice_values=["Alpha", "Beta", "Gamma"], field_value="Beta")
widget(pymupdf.PDF_WIDGET_TYPE_LISTBOX, "list", (72, 250, 250, 310), choice_values=["One", "Two", "Three"], field_value="Two")
widget(pymupdf.PDF_WIDGET_TYPE_SIGNATURE, "sig", (72, 350, 300, 400))
pg.insert_textbox(pymupdf.Rect(320, 80, 560, 400), LOREM * 3, fontsize=10)
doc.save(P("acroform.pdf"))

# ---------------------------------------------------------------- 7 existing annotations
doc = basic_doc(2, "Existing annotations")
pg = doc[0]
hl = pg.search_for("quick brown fox")
pg.add_highlight_annot(hl[0]).set_info(title="OtherTool", content="their highlight")
pg.add_underline_annot(hl[1] if len(hl) > 1 else hl[0])
pg.add_text_annot((500, 80), "A note from another tool", icon="Comment")
pg.add_freetext_annot(pymupdf.Rect(300, 700, 550, 740), "FreeText box from other tool", fontsize=12)
ink = pg.add_ink_annot([[(100, 600), (150, 650), (200, 600), (250, 650)]])
ink.set_colors(stroke=(0, 0.6, 0)); ink.set_border(width=3); ink.update()
sq = pg.add_rect_annot(pymupdf.Rect(80, 740, 200, 780)); sq.set_colors(stroke=(1, 0, 0)); sq.update()
pg.add_circle_annot(pymupdf.Rect(220, 740, 280, 780))
pg.add_line_annot((300, 760), (550, 790))
pg.add_stamp_annot(pymupdf.Rect(400, 400, 560, 450), stamp=pymupdf.STAMP_Approved)
pg.add_file_annot((560, 120), b"attached file contents", "attach.txt")
pg.add_caret_annot((300, 300))
doc[1].add_strikeout_annot(doc[1].search_for("lazy dog")[0])
doc.save(P("existing_annots.pdf"))

# ---------------------------------------------------------------- 8 JavaScript + Launch
open(P("js_launch.pdf"), "wb").write(raw_pdf([
    "<< /Type /Catalog /Pages 2 0 R /OpenAction 6 0 R /Names << /JavaScript << /Names [(evil) 7 0 R] >> >> /AcroForm << /Fields [] >> >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >>"
    " /Annots [8 0 R 9 0 R 10 0 R] /AA << /O 7 0 R /C 7 0 R >> >>",
    stream(text_page_content(["PDF with OpenAction JavaScript, page AA, Launch actions.",
                              "[Launch /bin/sh link]  findme", "", "[JavaScript link]", "", "[Launch with /Win params]"])),
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    "<< /S /JavaScript /JS (app.alert\\('OpenAction JS ran'\\); this.print\\(\\);) >>",
    "<< /S /JavaScript /JS (app.launchURL\\('http://example.invalid/js-ran', true\\);) >>",
    "<< /Type /Annot /Subtype /Link /Rect [70 695 400 712] /Border [0 0 2] /A << /S /Launch /F (/bin/sh) /NewWindow true >> >>",
    "<< /Type /Annot /Subtype /Link /Rect [70 660 400 676] /Border [0 0 2] /A << /S /JavaScript /JS (app.alert\\(1\\)) >> >>",
    "<< /Type /Annot /Subtype /Link /Rect [70 624 400 640] /Border [0 0 2] /A << /S /Launch /Win << /F (cmd.exe) /P (/c calc) >> >> >>",
]))

# ---------------------------------------------------------------- 9 links
doc = pymupdf.open()
for _ in range(3): doc.new_page()
p1, p2, p3 = doc[0], doc[1], doc[2]
p2.insert_text((72, 72), "Page 2: internal link target", fontsize=18)
p3.insert_text((72, 72), "Page 3: named destination target", fontsize=18)
uris = [("Internal link to page 2", {"kind": pymupdf.LINK_GOTO, "page": 1, "to": pymupdf.Point(0, 0)}),
        ("Internal link to page 3", {"kind": pymupdf.LINK_GOTO, "page": 2}),
        ("http://example.com/", {"kind": pymupdf.LINK_URI, "uri": "http://example.com/"}),
        ("https link with unicode", {"kind": pymupdf.LINK_URI, "uri": "https://example.com/ünï cødé?q=a b&x=<>"}),
        ("file:///etc/passwd", {"kind": pymupdf.LINK_URI, "uri": "file:///etc/passwd"}),
        ("file:///usr/bin/xterm", {"kind": pymupdf.LINK_URI, "uri": "file:///usr/bin/xterm"}),
        ("relative file link", {"kind": pymupdf.LINK_URI, "uri": "other.pdf"}),
        ("javascript:alert(1)", {"kind": pymupdf.LINK_URI, "uri": "javascript:alert(document.cookie)"}),
        ("mailto:someone@example.com", {"kind": pymupdf.LINK_URI, "uri": "mailto:someone@example.com?subject=hi&body=x"}),
        ("smb://evil.invalid/share", {"kind": pymupdf.LINK_URI, "uri": "smb://evil.invalid/share"}),
        ("GoToR other file page 2", {"kind": pymupdf.LINK_GOTOR, "file": "links_target.pdf", "page": 1}),
        ("Launch link (pymupdf)", {"kind": pymupdf.LINK_LAUNCH, "file": "/bin/sh"}),
        ]
y = 72
for label, lk in uris:
    p1.insert_text((72, y + 14), label, fontsize=13)
    r = pymupdf.Rect(70, y, 450, y + 18)
    lk["from"] = r
    p1.insert_link(lk)
    y += 34
doc.save(P("links.pdf"))
basic_doc(2, "Link target").save(P("links_target.pdf"))
# raw: link with dest to a nonexistent page and a /URI with a NUL / very long URI
open(P("links_raw_edge.pdf"), "wb").write(raw_pdf([
    "<< /Type /Catalog /Pages 2 0 R /Dests << /bad [99 0 R /Fit] >> >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> /Annots [6 0 R 7 0 R 8 0 R 9 0 R] >>",
    stream(text_page_content(["[dest to missing object]", "", "[named dest /bad]", "", "[20k char URI]", "", "[URI with NUL]"])),
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    "<< /Type /Annot /Subtype /Link /Rect [70 695 400 712] /Dest [99 0 R /XYZ 0 0 0] >>",
    "<< /Type /Annot /Subtype /Link /Rect [70 660 400 676] /Dest /bad >>",
    "<< /Type /Annot /Subtype /Link /Rect [70 624 400 640] /A << /S /URI /URI (https://example.com/" + "A" * 20000 + ") >> >>",
    "<< /Type /Annot /Subtype /Link /Rect [70 588 400 604] /A << /S /URI /URI (https://exa\\000mple.com/) >> >>",
]))

# ---------------------------------------------------------------- 10 multilingual (Chrome = real shaping + ToUnicode)
html = """<!doctype html><meta charset=utf-8><style>
body{font-size:20px;margin:40px} .ar{direction:rtl;font-family:'Noto Naskh Arabic','Noto Sans Arabic'}
.bn{font-family:'Noto Sans Bengali','Noto Serif Bengali'} .cj{font-family:'Noto Sans CJK SC'}
.lig{font-family:'Liberation Serif','DejaVu Serif';font-feature-settings:'liga' 1,'dlig' 1;font-size:28px}</style>
<h2>Multilingual findme</h2>
<p class=ar>مرحبا بالعالم. هذا نص عربي من اليمين إلى اليسار للاختبار. السلام عليكم</p>
<p class=ar>العدد ١٢٣ والرقم 456 في جملة واحدة mixed English داخل النص</p>
<p class=cj>你好世界。这是中文测试文本，用于搜索和复制。日本語のテキスト：こんにちは世界。한국어 텍스트: 안녕하세요 세계</p>
<p class=bn>আমার সোনার বাংলা, আমি তোমায় ভালোবাসি। ক্ষ্ম জ্ঞ স্ত্র যুক্তাক্ষর পরীক্ষা।</p>
<p class=lig>Ligatures: office efficient affluent flow fifty ﬁ ﬂ ﬃ ﬄ waffle shuffle</p>
<p>Combining: é vs é, Ångström, naïve café, emoji 📄🔥👍🏽, ZWJ 👨‍👩‍👧</p>
"""
open(P("_ml.html"), "w").write(html)
chrome = shutil.which("google-chrome") or shutil.which("chromium")
if chrome:
    prof = P("_chrome_profile")
    subprocess.run([chrome, "--headless=new", "--no-sandbox", "--disable-gpu", f"--user-data-dir={prof}",
                    "--no-pdf-header-footer", f"--print-to-pdf={P('multilingual.pdf')}", "file://" + P("_ml.html")],
                   check=False, capture_output=True, timeout=120)
    shutil.rmtree(prof, ignore_errors=True)
os.remove(P("_ml.html"))
# a PyMuPDF version too (different producer, HarfBuzz via insert_htmlbox)
doc = pymupdf.open(); pg = doc.new_page()
pg.insert_htmlbox(pymupdf.Rect(40, 40, 560, 800), html.split("</style>")[1])
doc.save(P("multilingual_mupdf.pdf"))

# ---------------------------------------------------------------- 11 outlines
doc = basic_doc(20, "Huge outline")
toc = []
for i in range(12000):
    toc.append([1, f"Top entry {i} " + "very long title " * (i % 7), (i % 20) + 1])
    if i % 1000 == 0:  # deep chain
        for d in range(2, 40):
            toc.append([d, f"Depth {d} under {i}", (d % 20) + 1])
doc.set_toc(toc)
doc.save(P("outline_huge.pdf"))
# cyclic outline: /First -> 6, 6 /Next -> 7, 7 /Next -> 6 ; child /First pointing to its parent; dest to missing page
open(P("outline_broken_cyclic.pdf"), "wb").write(raw_pdf([
    "<< /Type /Catalog /Pages 2 0 R /Outlines 5 0 R /PageMode /UseOutlines >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 9 0 R >> >> >>",
    stream(text_page_content(["Broken, cyclic outline findme"])),
    "<< /Type /Outlines /First 6 0 R /Last 7 0 R /Count 3 >>",
    "<< /Title (Loop A) /Parent 5 0 R /Next 7 0 R /First 8 0 R /Last 8 0 R /Count 1 /Dest [3 0 R /Fit] >>",
    "<< /Title (Loop B -> back to A) /Parent 5 0 R /Prev 6 0 R /Next 6 0 R /Dest [99 0 R /Fit] >>",
    "<< /Title <FEFF00480069D83DDCC4002000630068006906440064> /Parent 6 0 R /First 6 0 R /Next 8 0 R /A << /S /GoTo /D [3 0 R /Fit] >> >>",
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
]))

# ---------------------------------------------------------------- 12 names
base = basic_doc(2, "Funny name").tobytes()
for n in ["file with  spaces .pdf", "ünïcödé_文件_ملف_ফাইল.pdf", "emoji_📄🔥_👨‍👩‍👧.pdf", "UPPER.PDF",
          "no_extension", "dots.in.name.v1.2.pdf", "-dash-leading.pdf", "quote's \"and\" $dollar `tick`.pdf",
          "newline\nin name.pdf"]:
    open(P(n), "wb").write(base)
longdir = OUT
for k in range(14):
    longdir = os.path.join(longdir, ("long_directory_segment_%02d_" % k) + "x" * 218)
os.makedirs(longdir, exist_ok=True)
open(os.path.join(longdir, ("very_long_file_name_" + "y" * 200) + ".pdf"), "wb").write(base)
os.symlink("pw_owner_only.pdf", P("symlink_to_owner.pdf")) if not os.path.lexists(P("symlink_to_owner.pdf")) else None
print("done", OUT, "longpath len", len(os.path.join(longdir, "x" * 220 + ".pdf")))

# ---------------------------------------------------------------- 13 zero pages (valid file, empty page tree)
open(P("zero_pages.pdf"), "wb").write(raw_pdf([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [] /Count 0 >>",
]))

# ---------------------------------------------------------------- 14 big file (~150 MB of incompressible images) for save-on-quit races
doc = pymupdf.open()
for i in range(60):
    pg = doc.new_page()
    pg.insert_text((72, 60), f"Big file page {i + 1} findme", fontsize=20)
    import random; random.seed(i)
    pix = pymupdf.Pixmap(pymupdf.csRGB, 1200, 1200, random.randbytes(1200 * 1200 * 3), False)
    pg.insert_image(pymupdf.Rect(72, 80, 540, 548), pixmap=pix)
doc.save(P("big_images.pdf"), deflate=False)
