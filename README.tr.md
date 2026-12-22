# usecomputer

[English](README.md)

Claude'un bilgisayarı senin gibi kullanmasını sağlar. macOS, Linux ve Windows'ta çalışır. Ekran görüntüsüne bakar, fareyle tıklar, klavyeyle yazar, uygulama açıp kapatır, terminal komutu çalıştırır. Sağ üstte her zaman üstte duran bir sohbet kutusu var. İşi oradan verirsin, Claude da sorusunu orada sorar.

## Kurulum

Sistemine uygun kurucuyu [sürümler](https://github.com/devrim-1283/doneusecomputer/releases) sayfasından indir:

| Sistem | Kurucu |
|---|---|
| macOS 14 ve üstü, Apple silicon ve Intel | `usecomputer-<sürüm>-mac.dmg` |
| Windows 10 ve 11 | `usecomputer-<sürüm>-windows-x64.msi` |
| Debian 12, Ubuntu 22.04 ve üstü | `usecomputer-<sürüm>-linux-x64.deb` ya da `-linux-arm64.deb` |

Yönetici izni istemeyen paketleri, sessiz kurulumu ve Linux ile Windows'taki farkları [desktop/README.md](desktop/README.md) anlatıyor. Aşağısı Mac için.

Claude Code'u ayrıca kurman gerekmez. UseComputer ilk açılışta arar, yoksa Anthropic'in kendi kurucusuyla kurar, kendini MCP olarak ekler ve giriş sayfasını açmayı önerir. Kurmasını istemiyorsan kurallarda `installClaude` değerini `false` yap.

Mac'te DMG'yi açıp UseComputer'ı Uygulamalar'a sürükle. Uygulama imzalı ama Apple onaylı (notarized) değil, bu yüzden macOS ilk açılışta durdurur. Sistem Ayarları, Gizlilik ve Güvenlik bölümünde "Yine de Aç"a bas.

Kaynaktan kurmak için Xcode ve bir Apple imza kimliği gerekir:

```bash
./scripts/build-app.sh
```

API anahtarı ya da `.env` dosyası gerekmez, kutu Claude Code girişini kullanır.

Uygulamayı açınca kutu iki izin ister: Erişilebilirlik (tıklamak ve yazmak için) ve Ekran kaydı (görmek için). İkisini de Sistem Ayarları'nda sen açarsın. Ekran kaydını açtıktan sonra kutudaki "yeniden başlat" düğmesine bas.

## Kullanım

Kutuya yaz: `WhatsApp'ı aç, Ayşe'ye "Yoldayım" yaz`. Kutu bu iş için arka planda Claude Code'u çalıştırır ve senin Claude hesabını kullanır.

Kutuya `/` yazınca komut listesi açılır, ok tuşları ve Tab ile seçilir. `/new` ve `/clear` yeni sohbet başlatır, `/compact` uzayan sohbeti özetler. Claude Code'daki bütün skill'lerin de listededir, örneğin `/gunaydin`. Skill çalışınca sohbet, senin ayarların, hook'ların ve bağlantılarınla normal bir Claude Code oturumuna geçer ve `/new` yazana kadar orada kalır. Komutlar, skill'ler ve hook'lar mavi görünür. Yalnız "günaydın" yazarsan kutu skill'i önerir, kendiliğinden çalıştırmaz.

Ayarlardaki "Her şeye eriş" açıkken kutudaki Claude her sohbette MCP'lerini, skill'lerini ve dosyalarını da kullanır. Bu durumda sohbet biraz geç başlar ve limitinden daha çok harcar. Üstü çizili göz düğmesi kutuyu hemen gizler, menü çubuğundan ya da UseComputer'ı yeniden açınca geri gelir.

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

Kurallar `~/Library/Application Support/UseComputer/policy.json` dosyasında durur, değişiklik hemen geçerli olur. Kutudaki halka sohbet hafızasının (context) doluluğunu gösterir, fareyle üstüne gelince sayılar açılır, %80'de turuncuya döner. Yalnız kutudaki Claude'u ölçer. Gönder düğmesinin sağındaki halka 5 saatlik limiti gösterir, üstüne gelince haftalık limit ve sıfırlanma saatleri de açılır. Tam ekran işlerde Claude kutuyu küçültüp gizleyebilir, iş bitince ya da soru sorunca kutu geri gelir. Kutu gizliyken de Esc durdurur. Ayarlar menüsü kutudaki dişliden ya da menü çubuğundan açılır. "Sormadan çalış" tüm uygulamaları ve komutları onaysız açar. "İzin pencerelerine bas" açıkken Claude, görev o erişimi gerektiriyorsa macOS penceresinde İzin Ver'e basar. Buna UseComputer'ın kendi izin pencereleri de dahildir.

| Anahtar | Değer | Varsayılan |
|---|---|---|
| `defaultApp` | `allow`, `ask`, `deny` | `ask` |
| `apps` | bundle id başına kural | boş |
| `shell` | `allow`, `ask`, `deny` | `ask` |
| `skills` | `false` skill'leri kapatır, `shell` `deny` ise de kapalıdır | `true` |
| `fullAccess` | `true` her sohbeti MCP, skill ve dosya erişimiyle başlatır | `false` |
| `permissionDialogs` | `allow`, `ask`, `deny` | `ask` |
| `auditTypedText` | yazılan metin kayda girsin mi | `false` |
| `auditRetentionDays` | denetim kaydının saklanacağı gün | `90` |
| `maxScreenshotEdge` | görüntünün uzun kenarı, piksel | `1440` |
| `agentModel` | kutudaki Claude'un modeli | `opus` |
| `claudePath` | `claude` başka yerdeyse yolu | yok |
| `installClaude` | Claude Code yoksa açılışta kurulsun mu | `true` |
| `notesFolder` | Claude'un kendi notlarını yazdığı klasör | kurallar dosyasının yanı |
| `notesVault` | okuyabileceği not klasörü, örneğin Obsidian kasası | yok |

Skill içinde, Claude Code ayarlarının zaten izin verdiği araçlar sorulmadan çalışır. Kalanlara `shell` kuralı bakar: `allow` çalıştırır, `ask` kutuda onay kartı gösterir. Bir hook onay isterse kart her zaman çıkar.

Şirket yöneticisi aynı dosyayı `/Library/Application Support/UseComputer/policy.json` yoluna koyarsa oradaki değerler kullanıcınınkini ezer. Dosya bozuksa her şey kapanır.

Claude parola yöneticilerini ve macOS'un parola pencerelerini hiçbir ayarla kullanamaz, bunlar ekran görüntüsünde de çıkmaz. Claude masaüstü uygulamasını açabilir, görüp okuyabilir, kapatabilir. Orada tıklayamaz ve yazamaz, yoksa kendi onay penceresini kendisi onaylayabilirdi. Parola alanı açıkken yazma da reddedilir.

## Notlar

Claude uygulamalar hakkında öğrendiklerini kısa Markdown dosyaları olarak saklar, sonraki işten önce oraya bakar. Yalnız `notesFolder` içine yazar. `notesVault` verilirse senin notlarını da arayıp okur. Okuduğu notlar kullandığın modele gider.

## Gizlilik ve disk

Ekran görüntüsü diske yazılmaz, bellekten Claude'a gider. Kutunun kendi Claude oturumu da geçmiş dosyası bırakmaz. Skill ve "Her şeye eriş" oturumları bunun dışında, onlar her Claude Code oturumu gibi kaydedilir. Dışarıdan bağlanan bir Claude Code oturumu ise görüntüleri kendi geçmişine (`~/.claude/projects`) kaydeder. Görüntü başına yer 70-260 KB'dır.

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
