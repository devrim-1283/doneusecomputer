# usecomputer

[English](README.md)

Claude'un Mac'i senin gibi kullanmasını sağlar. Ekran görüntüsüne bakar, fareyle tıklar, klavyeyle yazar, uygulama açıp kapatır, terminal komutu çalıştırır. Sağ üstte her zaman üstte duran bir sohbet kutusu var. İşi oradan verirsin, Claude da sorusunu orada sorar.

## Kurulum

macOS 14 ya da üstü, Xcode ve bir Apple imza kimliği gerekir.

```bash
./scripts/build-app.sh
```

```bash
claude mcp add --scope user usecomputer -- ~/Applications/UseComputer.app/Contents/MacOS/UseComputer mcp
```

API anahtarı ya da `.env` dosyası gerekmez, kutu var olan Claude Code girişini kullanır.

Uygulamayı açınca kutu iki izin ister: Erişilebilirlik (tıklamak ve yazmak için) ve Ekran kaydı (görmek için). İkisini de Sistem Ayarları'nda sen açarsın. Ekran kaydını açtıktan sonra kutudaki "yeniden başlat" düğmesine bas.

## Kullanım

Kutuya yaz: `WhatsApp'ı aç, Ayşe'ye "Yoldayım" yaz`. Kutu bu iş için arka planda Claude Code'u çalıştırır ve senin Claude hesabını kullanır.

Claude Code'dan da aynı işi isteyebilirsin. O oturum Mac'i kullanırken kutuya yazdıkların ona gider. Oturum bitmişse mesajı kutunun kendi Claude'u alır.

Durdurmak için Esc'e ya da "Durdur"a bas. Yeniden yazana kadar hiçbir şeye dokunmaz.

## Araçlar

| Alan | Araçlar |
|---|---|
| Ekran | `screenshot`, `ui_read`, `wait` |
| Fare ve klavye | `click`, `move`, `drag`, `scroll`, `type`, `key` |
| Uygulama ve terminal | `app_list`, `app_open`, `app_quit`, `shell` |
| Sohbet | `chat_say`, `chat_ask`, `chat_wait`, `chat_box` |
| Notlar | `notes_search`, `notes_read`, `notes_write` |

## Kurallar

Kurallar `~/Library/Application Support/UseComputer/policy.json` dosyasında durur, değişiklik hemen geçerli olur. Kutudaki halka sohbet hafızasının (context) doluluğunu gösterir, tıklayınca sayılar açılır, %80'de turuncuya döner. Yalnız kutudaki Claude'u ölçer. Gönder düğmesinin sağındaki halka 5 saatlik limiti gösterir, tıklayınca haftalık limit ve sıfırlanma saatleri de açılır. Tam ekran işlerde Claude kutuyu küçültüp gizleyebilir, iş bitince ya da soru sorunca kutu geri gelir. Kutu gizliyken de Esc durdurur. Ayarlar menüsü kutudaki dişliden ya da menü çubuğundan açılır. "Sormadan çalış" tüm uygulamaları ve komutları onaysız açar. "İzin pencerelerine bas" açıkken Claude, görev o erişimi gerektiriyorsa macOS penceresinde İzin Ver'e basar. Buna UseComputer'ın kendi izin pencereleri de dahildir.

| Anahtar | Değer | Varsayılan |
|---|---|---|
| `defaultApp` | `allow`, `ask`, `deny` | `ask` |
| `apps` | bundle id başına kural | boş |
| `shell` | `allow`, `ask`, `deny` | `ask` |
| `permissionDialogs` | `allow`, `ask`, `deny` | `ask` |
| `auditTypedText` | yazılan metin kayda girsin mi | `false` |
| `auditRetentionDays` | denetim kaydının saklanacağı gün | `90` |
| `maxScreenshotEdge` | görüntünün uzun kenarı, piksel | `1440` |
| `agentModel` | kutudaki Claude'un modeli | `opus` |
| `claudePath` | `claude` başka yerdeyse yolu | yok |
| `notesFolder` | Claude'un kendi notlarını yazdığı klasör | kurallar dosyasının yanı |
| `notesVault` | okuyabileceği not klasörü, örneğin Obsidian kasası | yok |

Şirket yöneticisi aynı dosyayı `/Library/Application Support/UseComputer/policy.json` yoluna koyarsa oradaki değerler kullanıcınınkini ezer. Dosya bozuksa her şey kapanır.

Claude parola yöneticilerini ve macOS'un parola pencerelerini hiçbir ayarla kullanamaz, bunlar ekran görüntüsünde de çıkmaz. Claude masaüstü uygulamasını açabilir, görüp okuyabilir, kapatabilir. Orada tıklayamaz ve yazamaz, yoksa kendi onay penceresini kendisi onaylayabilirdi. Parola alanı açıkken yazma da reddedilir.

## Notlar

Claude uygulamalar hakkında öğrendiklerini kısa Markdown dosyaları olarak saklar, sonraki işten önce oraya bakar. Yalnız `notesFolder` içine yazar. `notesVault` verilirse senin notlarını da arayıp okur. Okuduğu notlar kullandığın modele gider.

## Gizlilik ve disk

Ekran görüntüsü diske yazılmaz, bellekten Claude'a gider. Kutunun kendi Claude oturumu da geçmiş dosyası bırakmaz. Dışarıdan bağlanan bir Claude Code oturumu ise görüntüleri kendi geçmişine (`~/.claude/projects`) kaydeder. Görüntü başına yer 70-260 KB'dır.

Her araç çağrısı `~/Library/Application Support/UseComputer/audit/` altında günlük dosyaya tek satır olarak düşer. Komutlar açık yazılır, yazılan metnin yalnız uzunluğu görünür.

## Bilinen sınırlar

- Aynı macOS kullanıcısıyla çalışan her program sokete bağlanabilir. "Sormadan çalış" açıkken bu program da Mac'i kullanabilir.
- Ekran kilitliyken çalışmaz.
- Aynı anda fareyi sen de kullanırsan odak değişir. Yazma işlemi odağın kaydığını görünce durur.
- Uygulama Apple'a onaylatılmadı (notarization), başka Mac'lere dağıtmadan önce Developer ID imzası gerekir.

## Geliştirme

```bash
swift test
```

```bash
python3 scripts/mcp_client.py .build/debug/UseComputer screenshot '{}'
```

`scripts/app_tour.py` kurulu uygulamaları tek tek açıp görülebildiğini denetler. Mimari notları [docs/design.md](docs/design.md) dosyasında, güvenlik notları [SECURITY.md](SECURITY.md) dosyasında.

## Lisans

[MIT](LICENSE)
