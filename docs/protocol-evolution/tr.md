# Protokolün gelişimi

[English](README.md) · [Deutsch](de.md) · [Español](es.md) · [Français](fr.md) · [日本語](ja.md) · [한국어](ko.md) · [Português](pt.md) · [Русский](ru.md) · **Türkçe** · [简体中文](zh-cn.md)

**İç inceleme · 2026-12-17** · [Protokolün gelişimi](https://genoryn.io/tr/protocol-evolution) · [İngilizce teknik rapor](../audit/2026-12-17-protocol-evolution.md)

## Blok zincirini koruyarak kodu değiştirmek

Yeni bir uygulama, önceki sürümün doğruladığı ödemeleri aynı şekilde doğrulayabilir mi? Genoryn’in modüler sürümünü 1.0.82 ile karşılaştırdık ve uyumluluğun sınırlarını araştırdık.

> Değişiklikler ayrı bir geliştirme dalında yer alıyor. Ana ağın (Mainnet) kuralları ve indirilebilen sürümler değişmedi. Etkinleştirme için bir blok yüksekliği belirlenmedi.

| Yeniden işlenen Mainnet blokları | Devnet’te aynı sonucu veren testler | Her yönde birer test ödemesi |
| --- | --- | --- |
| **61 851** | **256 / 256** | **2 / 2** |

## Kodda neler değişti?

Geliştirme sürümünde dört işlem birbirinden ayrıldı. Madencilik için girdi hazırlama, blok kimliğini hesaplama, işlem kimliğini hesaplama ve imzalanacak verileri hazırlama artık ayrı ayrı yürütülüyor. Her işlemde önceki kurallar geçerliliğini koruyor.

Cüzdan dosyasını şifreleyen kod ile dosyayı kaydeden kod artık birbirinden ayrı. Dosya biçimi ve parola denetimleri değişmedi. Cüzdanı açtığınızda dosya başka bir biçime dönüştürülmüyor.

## Bir bileşeni değiştirmenin iki yolu

### 01 · Aynı algoritma, farklı uygulama

SHA3-256’ya verileri parça parça iletmek yerine girdinin tamamını tek bir arabellekte topladık. Referans sürüm, yeni kod ve bu alternatif uygulama 256 testin tamamında aynı sonucu verdi. Hangi blokların reddedileceği konusunda da sonuçlar birebir örtüştü.

### 02 · Farklı kural, farklı sonuç

Devnet’te ayrı bir deneyde, madencilik girdisini hazırlarken kullanılan özet fonksiyonunu değiştirdik. İlk 111 testte sonuçlar eşleşti. Ardından test düğümü, 7. blok yüksekliğinde referans kurallarına göre geçerli bir bloku reddetti. Bu durum yalnızca test zincirinde yaşandı.

## İncelemede neleri doğruladık?

Mainnet’in kayıtlı bir kopyasında ilk bloktan 61.850 numaralı bloka kadar tüm blokları yeniden işledik. Kaydedilen 61.851 ağ durumunun tamamı referansla eşleşti. İnceleme 2.859 işlemi kapsadı. Üretilen GNR miktarı, işlem ücretleri, yapılan ödemeler, madencilere henüz ödenmemiş ödüller ve ödül havuzunun bakiyesi tam olarak tutuyordu.

Kayıtlı kopyadaki son blok

`c867eb6c6bf61a53cd714fcff328725f7ef503504c126cbb04cfac311042dcd7`

Ağ kopyası belirli bir blokta sona eriyor. Her kullanıcının özel bakiyesi herkese açık kayıtlardan öğrenilemez. Kurtarma ve ödeme testlerinde geçici cüzdanlar kullandık.

Devnet’te 1.0.82 paketindeki Windows cüzdanı, yeni sürümdeki cüzdana 0,25 GNR gönderdi ve 0,10 GNR geri aldı. Her iki ödemede de test parası kullanıldı. Paketle gelen motor kendi sürümünü 1.0.71 olarak bildiriyor. İki düğüm de diğerinin test veritabanını yeniden açabildi. Her iki veritabanındaki geçmiş kayıtları eşleşti.

Zincir yeniden düzenlendiğinde borsa yazılımı, test amacıyla yapılan bir para yatırma işlemini geri aldı. Aynı ödeme yeniden göründüğünde yazılım inceleme istedi ve tutarın ikinci kez hesaba geçmesini önledi.

> Bu iç incelemede yapay zekâ desteğinden yararlandık. İnceleme bağımsız bir sertifikasyon niteliği taşımıyor.

## Bu çalışma neleri mümkün kılıyor?

Geçerli girdilerin, sonuçların ve zincir seçim kurallarının tümü eşdeğer kaldığı sürece geliştiriciler bir bileşenin kodunu sert çatallanmaya gerek kalmadan değiştirebilir. Testler farklılıkları ortaya çıkarabilir, ancak gelecekteki her blok için eşdeğerliği kanıtlayamaz.

Bir algoritma hangi blokların geçerli sayılacağını değiştiriyorsa sert çatallanma yine de gerekebilir. Bağımsız bir kriptografi incelemesi, kurtarma tatbikatları ve ağ katılımcılarıyla koordinasyon hâlâ gerekli. Ağın yüz yıl boyunca çalışmasını hedefliyoruz. Böyle bir süreyi garanti edemeyiz.

## Cüzdan sahipleri ne yapmalı?

Mevcut cüzdanınızı ve şifrelenmiş yedeğinizi saklayın. Bu araştırma için para göndermeniz, yeni bir adres oluşturmanız veya herhangi bir dosya indirmeniz gerekmiyor. Kurtarma ifadenizi hiçbir web sitesine girmeyin.

[1.0.82 sürümünde kriptografik çeviklik](https://genoryn.io/tr/cryptographic-agility) · [Test sonuçları](../audit/2026-12-17-protocol-evolution.json)
