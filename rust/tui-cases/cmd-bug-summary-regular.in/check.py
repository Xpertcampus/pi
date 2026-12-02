import glob, hashlib, re, zipfile
z = zipfile.ZipFile(glob.glob("pi-bug-report-*.zip")[0])
print([(i.filename, i.compress_type, i.flag_bits) for i in z.infolist()])
for name in z.namelist():
    t = z.read(name).decode()
    t = re.sub(r'"(id|parentId|leafId|sessionId|timestamp|createdAt|cwd|durationMs|runtime|userAgent)": ?("[^"]*"|[0-9.]+)', "", t)
    t = re.sub(r'\s*"PI_RUST_TUI",', "", t)
    print(name, len(t.splitlines()), hashlib.sha1(t.encode()).hexdigest()[:12])
print("done-" + str(1 + 1))
