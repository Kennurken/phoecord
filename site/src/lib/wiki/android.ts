import type { TPage } from "./types.ts";

export const PAGE: TPage = {
  slug: "android",
  group: "use",
  title: ["PhoeCord on Android", "PhoeCord на Android", "Android'de PhoeCord"],
  short: ["Android", "Android", "Android"],
  lead: [
    "Where PhoeCord is inside Discord on a phone, how to switch its plugins, and what happens after crashes.",
    "Где PhoeCord в Discord на телефоне, как переключать плагины и что происходит после падений.",
    "PhoeCord telefondaki Discord'un neresinde, eklentiler nasıl açılıp kapanır ve çökmelerden sonra ne olur.",
  ],
  description: [
    "Using PhoeCord in Discord Phoenix on Android: the PhoeCord row in Settings, a plugin's own page, the chat commands, and the list of plugins.",
    "PhoeCord в Discord Phoenix на Android: строка PhoeCord в настройках, страница плагина, команды в чате и список плагинов.",
    "Android'de Discord Phoenix içinde PhoeCord: Ayarlar'daki PhoeCord satırı, eklenti sayfası, sohbet komutları ve eklenti listesi.",
  ],
  sections: [
    {
      id: "android-settings",
      title: ["The PhoeCord row in Settings", "Строка PhoeCord в настройках", "Ayarlar'daki PhoeCord satırı"],
      blocks: [
        { note: [
          "PhoeCord works only in Phoenix, Discord's new client, and for now Phoenix on a phone needs an account with Nitro. Check this [before you install](/guides/phoecord-android). I am working on Phoenix without Nitro, there is no date yet.",
          "PhoeCord работает только в Phoenix, новом клиенте Discord, а Phoenix на телефоне пока требует аккаунт с Nitro. Проверьте это [до установки](/ru/guides/phoecord-android). Я работаю над тем, чтобы Phoenix работал без Nitro, срока пока нет.",
          "PhoeCord yalnızca Discord'un yeni istemcisi Phoenix içinde çalışır ve telefonda Phoenix için şimdilik Nitro'lu bir hesap gerekiyor. Bunu [kurmadan önce](/guides/phoecord-android) kontrol et. Phoenix'in Nitro olmadan çalışması üzerinde çalışıyorum, henüz bir tarih yok.",
        ] },
        { p: [
          "First install PhoeCord from your computer: [the guide](/guides/phoecord-android). Then open Discord's settings on the phone. **PhoeCord** is a row at the top, under the search box.",
          "Сначала поставьте PhoeCord с компьютера: [инструкция](/guides/phoecord-android). Потом откройте настройки Discord на телефоне. Строка **PhoeCord** находится вверху, под поиском.",
          "Önce PhoeCord'u bilgisayarından kur: [rehber](/guides/phoecord-android). Sonra telefonda Discord'un ayarlarını aç. **PhoeCord** satırı üstte, arama kutusunun altındadır.",
        ] },
        { p: [
          "Its page lists the plugins with a switch for each. A switch takes effect at once and is kept after a restart. NoTrack and MessageLogger are on from the start. The page is in English.",
          "На её странице список плагинов, у каждого свой переключатель. Переключатель действует сразу и запоминается после перезапуска. NoTrack и MessageLogger включены с самого начала. Страница на английском.",
          "Sayfasında eklentiler listelenir, her birinin bir anahtarı vardır. Anahtar hemen etki eder ve yeniden başlatmadan sonra da öyle kalır. NoTrack ve MessageLogger baştan açıktır. Sayfa İngilizcedir.",
        ] },
        { p: [
          "If the row is missing, the chat commands below still work.",
          "Если строки нет, команды в чате всё равно работают.",
          "Satır görünmüyorsa aşağıdaki sohbet komutları yine de çalışır.",
        ] },
      ],
    },
    {
      id: "android-plugin-page",
      title: ["A plugin's own page", "Страница плагина", "Eklentinin kendi sayfası"],
      blocks: [
        { p: [
          "A plugin with settings has an arrow in its row. Press the name to open its page, press the switch to switch it. The page has switches, choices and numbers with a button for less and one for more.",
          "У плагина с настройками в строке есть стрелка. Нажмите на название, чтобы открыть его страницу, а на переключатель, чтобы включить или выключить. На странице есть переключатели, выбор из вариантов и числа с кнопками «меньше» и «больше».",
          "Ayarı olan eklentinin satırında bir ok vardır. Sayfasını açmak için adına, açıp kapatmak için anahtarına dokun. Sayfada anahtarlar, seçenekler ve azaltma ile artırma düğmeli sayılar bulunur.",
        ] },
        { p: [
          "Texts and lists, such as ignored users or your own rules, are only shown: they cannot be changed on the phone yet.",
          "Тексты и списки, например игнорируемые пользователи или свои правила, только показываются: на телефоне их пока нельзя изменить.",
          "Yok sayılan kullanıcılar veya kendi kuralların gibi metinler ve listeler yalnızca gösterilir: telefonda henüz değiştirilemez.",
        ] },
      ],
    },
    {
      id: "android-commands",
      title: ["Commands in a chat", "Команды в чате", "Sohbetteki komutlar"],
      blocks: [
        { p: [
          "Type `/` in any chat. Only you see the answers.",
          "Наберите `/` в любом чате. Ответы видите только вы.",
          "Herhangi bir sohbete `/` yaz. Yanıtları yalnızca sen görürsün.",
        ] },
        { table: {
          head: [["Command", "Команда", "Komut"], ["What it does", "Что делает", "Ne yapar"]],
          rows: [
            ["`/phoecord plugins`", ["Lists the plugins and which are on", "Показывает плагины и какие из них включены", "Eklentileri ve hangilerinin açık olduğunu listeler"]],
            ["`/phoecord toggle`", ["Switches one plugin on or off", "Включает или выключает один плагин", "Bir eklentiyi açar veya kapatır"]],
            ["`/phoecord gifname`", ["Keeps the list of names for GifNames", "Хранит список имён для GifNames", "GifNames'in ad listesini tutar"]],
          ],
        } },
        { p: [
          "NoBlockedMessages and NewGuildSettings start to work after Discord is closed and opened again.",
          "NoBlockedMessages и NewGuildSettings начинают работать после того, как Discord закрыли и открыли снова.",
          "NoBlockedMessages ve NewGuildSettings, Discord kapatılıp yeniden açılınca çalışmaya başlar.",
        ] },
      ],
    },
    {
      id: "android-crashes",
      title: ["After crashes", "После падений", "Çökmelerden sonra"],
      blocks: [
        { ul: [
          [
            "**PhoeCord is gone:** after two crashes Discord goes back to its old client by itself, and PhoeCord is not there. Open **Settings → Phoenix** and press **Switch to Phoenix**.",
            "**PhoeCord пропал:** после двух падений Discord сам возвращается на старый клиент, а в нём PhoeCord нет. Откройте **Настройки → Phoenix** и нажмите **Switch to Phoenix**.",
            "**PhoeCord kaybolduysa:** Discord iki çökmeden sonra kendiliğinden eski istemcisine döner ve orada PhoeCord yoktur. **Ayarlar → Phoenix** sayfasını aç ve **Switch to Phoenix** düğmesine bas.",
          ],
          [
            "**All plugins are off:** on Android 11 and later, after two starts in a row that crashed or hung within 75 seconds, PhoeCord switches every plugin off. Switch them on again one by one to find the one that causes it.",
            "**Все плагины выключены:** на Android 11 и новее, если два запуска подряд упали или зависли в первые 75 секунд, PhoeCord выключает все плагины. Включайте их по одному, чтобы найти виновника.",
            "**Tüm eklentiler kapandıysa:** Android 11 ve sonrasında, art arda iki açılış 75 saniye içinde çöker veya donarsa PhoeCord bütün eklentileri kapatır. Sorun çıkaranı bulmak için onları tek tek yeniden aç.",
          ],
        ] },
      ],
    },
    {
      id: "android-plugins",
      title: ["Plugins on Android", "Плагины на Android", "Android'deki eklentiler"],
      blocks: [
        { p: [
          "These can be switched on. What each does is on the [plugins page](/plugins).",
          "Эти плагины можно включить. Что делает каждый, описано на [странице плагинов](/plugins).",
          "Şu eklentiler açılabilir. Her birinin ne yaptığı [eklentiler sayfasında](/plugins) yazar.",
        ] },
        { p: "NoTrack, MessageLogger, AnonymiseFileNames, AnsiColors, BetterGifAltText, ClearURLs, FakeProfileThemes, FixCodeblockGap, FixEmbeds, GifNames, iLoveSpam, ImageLink, NewGuildSettings, NoBlockedMessages, NoProfileThemes, NoReplyMention, NormalizeMessageLinks, OnePingPerDM, SendTimestamps, StickerPaste, Unindent, ValidReply, ValidUser, WriteUppercase." },
        { p: [
          "Not everything from the desktop is here. The screens of Phoenix on phones are built differently, so plugins that draw on screen have to be written anew. Some others need things PhoeCord on Android cannot do yet.",
          "Здесь не всё, что есть на компьютере. Экраны Phoenix на телефонах устроены иначе, поэтому плагины, которые что-то рисуют на экране, нужно писать заново. Некоторым другим нужно то, чего PhoeCord на Android пока не умеет.",
          "Bilgisayardaki her şey burada yok. Telefonlarda Phoenix'in ekranları farklı yapılmıştır, bu yüzden ekrana bir şey çizen eklentilerin yeniden yazılması gerekir. Bazı diğerleri de Android'deki PhoeCord'un henüz yapamadığı şeyler ister.",
        ] },
        { ul: [
          [
            "**MessageLogger** writes \"Deleted\" and the earlier versions into the message's text.",
            "**MessageLogger** дописывает пометку \"Deleted\" и прежние версии прямо в текст сообщения.",
            "**MessageLogger**, \"Deleted\" notunu ve önceki sürümleri doğrudan mesajın metnine yazar.",
          ],
          [
            "**NoTrack** blocks Discord's own analytics. Crash reports and the statistics of the Google and AppsFlyer libraries still go out.",
            "**NoTrack** блокирует аналитику самого Discord. Отчёты о сбоях и статистика библиотек Google и AppsFlyer всё равно отправляются.",
            "**NoTrack**, Discord'un kendi analitiğini engeller. Çökme raporları ile Google ve AppsFlyer kitaplıklarının istatistikleri yine gönderilir.",
          ],
          [
            "**OnePingPerDM** works while Discord is open. Push notifications come as before.",
            "**OnePingPerDM** действует, пока Discord открыт. Push-уведомления приходят как раньше.",
            "**OnePingPerDM**, Discord açıkken çalışır. Anlık bildirimler eskisi gibi gelir.",
          ],
        ] },
      ],
    },
  ],
};
