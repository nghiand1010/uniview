//! User interface translations.
//!
//! `t(K::...)` returns the text in the current language; `tf` fills `{0}`, `{1}`… placeholders.
//! To add a language: add a variant to `Lang`, append it to `ALL`, and add one column to every row of `row()`.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    Vi,
    Zh,
    Ja,
    Ko,
    Es,
    Fr,
    De,
    Pt,
    Ru,
    Id,
}

/// Column order of every translation row.
pub const ALL: [Lang; 11] = [Lang::En, Lang::Vi, Lang::Zh, Lang::Ja, Lang::Ko, Lang::Es, Lang::Fr, Lang::De, Lang::Pt, Lang::Ru, Lang::Id];

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Vi => "vi",
            Lang::Zh => "zh",
            Lang::Ja => "ja",
            Lang::Ko => "ko",
            Lang::Es => "es",
            Lang::Fr => "fr",
            Lang::De => "de",
            Lang::Pt => "pt",
            Lang::Ru => "ru",
            Lang::Id => "id",
        }
    }

    /// The language's name written in that language (shown in the picker).
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Vi => "Tiếng Việt",
            Lang::Zh => "简体中文",
            Lang::Ja => "日本語",
            Lang::Ko => "한국어",
            Lang::Es => "Español",
            Lang::Fr => "Français",
            Lang::De => "Deutsch",
            Lang::Pt => "Português (Brasil)",
            Lang::Ru => "Русский",
            Lang::Id => "Bahasa Indonesia",
        }
    }

    /// Accepts codes like "vi", "vi-VN", "zh_CN", "pt-BR".
    pub fn from_code(code: &str) -> Option<Lang> {
        let lower = code.trim().to_ascii_lowercase();
        let prefix = lower.split(['-', '_', '.']).next().unwrap_or("");
        ALL.into_iter().find(|l| l.code() == prefix)
    }

    /// Needs a CJK font to render.
    pub fn is_cjk(self) -> bool {
        matches!(self, Lang::Zh | Lang::Ja | Lang::Ko)
    }

    fn index(self) -> usize {
        ALL.iter().position(|l| *l == self).unwrap_or(0)
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set(lang: Lang) {
    CURRENT.store(lang.index() as u8, Ordering::Relaxed);
}

pub fn current() -> Lang {
    ALL.get(CURRENT.load(Ordering::Relaxed) as usize).copied().unwrap_or(Lang::En)
}

/// Saved choice, else the operating system's language, else English.
pub fn detect(saved: Option<String>) -> Lang {
    saved
        .as_deref()
        .and_then(Lang::from_code)
        .or_else(|| sys_locale::get_locale().as_deref().and_then(Lang::from_code))
        .unwrap_or(Lang::En)
}

pub fn t(k: K) -> &'static str {
    row(k)[current().index()]
}

pub fn tf(k: K, args: &[&dyn std::fmt::Display]) -> String {
    let mut s = t(k).to_string();
    for (i, a) in args.iter().enumerate() {
        s = s.replace(&format!("{{{i}}}"), &a.to_string());
    }
    s
}

/// Rejection codes sent between peers / by the server, translated on the receiving side.
pub fn reason_for_code(code: &str) -> Option<&'static str> {
    Some(t(match code {
        "busy" => K::PeerBusy,
        "locked" => K::Locked,
        "bad_password" => K::BadPassword,
        "offline" => K::Offline,
        "rate_limited" => K::RateLimited,
        "denied" => K::Denied,
        "no_answer" => K::NoAnswer,
        _ => return None,
    }))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum K {
    Ready,
    NewVersion,
    Browse,
    AllowBrowse,
    BrowseDenied,
    ThisComputer,
    OtherComputer,
    Places,
    Refresh,
    BrowseSend,
    BrowseGet,
    BrowseMore,
    Chat,
    ChatHint,
    ChatSend,
    ChatWaiting,
    ChatEmpty,
    Rejected,
    WebrtcError,
    SetupError,
    PeerLeft,
    PeerBusy,
    Locked,
    BadPassword,
    Offline,
    RateLimited,
    Replaced,
    Denied,
    NoAnswer,
    WaitAccept,
    AskTitle,
    AskWarning,
    AskControl,
    AskView,
    AskDeny,
    AskSetting,
    RotateSetting,
    NotVerified,
    OldHostTitle,
    OldHostWarning,
    OldHostGo,
    OldViewer,
    SendFile,
    Files,
    AllowFiles,
    FileAccept,
    Cancel,
    OpenFolder,
    ClearList,
    FsAsking,
    FsWaiting,
    FsPaused,
    FsDone,
    FsRefused,
    FsCancelled,
    FsFailed,
    NoFolders,
    DropHere,
    Keys,
    SystemKeys,
    SystemKeysHint,
    CadHint,
    ViewOnly,
    ScreenN,
    Smooth,
    Sharp,
    StConnecting,
    StConnected,
    StRelayed,
    Failed,
    NoGraphics,
    StUnstable,
    NoDirect,
    InOtherSession,
    Timeout,
    FindingServer,
    ConnectingTo,
    ServerFail,
    ServerNoResp,
    ServerLost,
    Reconnecting,
    Starting,
    IdMust9,
    NotSelf,
    NoServer,
    Tagline,
    AllowTitle,
    AllowDesc,
    YourId,
    PasswordLabel,
    NewPw,
    NewPwHint,
    AllowControl,
    MacPerm,
    Wayland,
    ControlTitle,
    ControlDesc,
    PartnerId,
    PasswordHint,
    Connecting,
    Connect,
    ServerSettings,
    ServerHint,
    Optional,
    SaveReconnect,
    Controlling,
    Disconnect,
    ExitFullscreen,
    Fullscreen,
    BeingControlled,
    Language,
    Copy,
    Copied,
    CopyInvite,
    Invite,
}

#[rustfmt::skip]
fn row(k: K) -> [&'static str; 11] {
    //       en, vi, zh, ja, ko, es, fr, de, pt, ru, id
    match k {
        K::Ready => ["Ready (connected to server)", "Sẵn sàng kết nối (đã kết nối máy chủ)", "就绪（已连接服务器）", "準備完了（サーバーに接続済み）", "준비됨 (서버에 연결됨)", "Listo (conectado al servidor)", "Prêt (connecté au serveur)", "Bereit (mit Server verbunden)", "Pronto (conectado ao servidor)", "Готово (подключено к серверу)", "Siap (terhubung ke server)"],
        K::NewVersion => ["Version {0} is available – download", "Đã có bản {0} – tải về", "新版本 {0} 已发布 – 下载", "バージョン {0} が利用可能 – ダウンロード", "새 버전 {0} 사용 가능 – 다운로드", "Versión {0} disponible – descargar", "Version {0} disponible – télécharger", "Version {0} verfügbar – herunterladen", "Versão {0} disponível – baixar", "Доступна версия {0} – скачать", "Versi {0} tersedia – unduh"],
        K::Chat => ["Chat", "Trò chuyện", "聊天", "チャット", "채팅", "Chat", "Discussion", "Chat", "Chat", "Чат", "Obrolan"],
        K::ChatHint => ["Write a message", "Nhập tin nhắn", "输入消息", "メッセージを入力", "메시지 입력", "Escribe un mensaje", "Écrire un message", "Nachricht schreiben", "Escreva uma mensagem", "Введите сообщение", "Tulis pesan"],
        K::ChatSend => ["Send", "Gửi", "发送", "送信", "보내기", "Enviar", "Envoyer", "Senden", "Enviar", "Отправить", "Kirim"],
        K::ChatWaiting => ["Not delivered yet", "Chưa gửi tới", "尚未送达", "未配信", "아직 전달되지 않음", "Aún no entregado", "Pas encore remis", "Noch nicht zugestellt", "Ainda não entregue", "Ещё не доставлено", "Belum terkirim"],
        K::ChatEmpty => ["Messages are deleted when the session ends.", "Tin nhắn sẽ bị xóa khi phiên kết thúc.", "会话结束后消息将被删除。", "メッセージはセッション終了時に削除されます。", "세션이 끝나면 메시지가 삭제됩니다.", "Los mensajes se borran al terminar la sesión.", "Les messages sont supprimés à la fin de la session.", "Nachrichten werden am Ende der Sitzung gelöscht.", "As mensagens são apagadas ao fim da sessão.", "Сообщения удаляются по окончании сеанса.", "Pesan dihapus saat sesi berakhir."],
        K::Browse => ["Browse files", "Duyệt tệp", "浏览文件", "ファイルを参照", "파일 찾아보기", "Explorar archivos", "Parcourir les fichiers", "Dateien durchsuchen", "Procurar arquivos", "Обзор файлов", "Jelajahi file"],
        K::AllowBrowse => ["Let the other side open all my folders and save files there", "Cho phép bên kia xem mọi thư mục của tôi và lưu tệp vào đó", "允许对方打开我的所有文件夹并在其中保存文件", "相手がすべてのフォルダーを開き、そこにファイルを保存することを許可", "상대방이 내 모든 폴더를 열고 파일을 저장하도록 허용", "Permitir que abran todas mis carpetas y guarden archivos en ellas", "Autoriser l'autre à ouvrir tous mes dossiers et à y enregistrer des fichiers", "Der Gegenseite erlauben, alle meine Ordner zu öffnen und dort Dateien zu speichern", "Permitir que abram todas as minhas pastas e salvem arquivos nelas", "Разрешить открывать все мои папки и сохранять в них файлы", "Izinkan pihak lain membuka semua folder saya dan menyimpan file di sana"],
        K::BrowseDenied => ["The person at the other computer has to allow this in Uniview first.", "Người ngồi máy bên kia cần cho phép việc này trong Uniview trước.", "需要对方先在 Uniview 中允许此操作。", "先に相手側が Uniview で許可する必要があります。", "먼저 상대방이 Uniview에서 허용해야 합니다.", "La persona del otro equipo debe permitirlo antes en Uniview.", "La personne à l'autre ordinateur doit d'abord l'autoriser dans Uniview.", "Die Person am anderen Computer muss dies zuerst in Uniview erlauben.", "A pessoa no outro computador precisa permitir isso primeiro no Uniview.", "Сначала это должен разрешить в Uniview человек за другим компьютером.", "Orang di komputer lain harus mengizinkannya dulu di Uniview."],
        K::ThisComputer => ["This computer", "Máy này", "此电脑", "このコンピューター", "이 컴퓨터", "Este equipo", "Cet ordinateur", "Dieser Computer", "Este computador", "Этот компьютер", "Komputer ini"],
        K::OtherComputer => ["Other computer", "Máy bên kia", "对方电脑", "相手のコンピューター", "상대방 컴퓨터", "El otro equipo", "L'autre ordinateur", "Anderer Computer", "Outro computador", "Другой компьютер", "Komputer lain"],
        K::Places => ["Drives and folders", "Ổ đĩa và thư mục", "驱动器和文件夹", "ドライブとフォルダー", "드라이브 및 폴더", "Unidades y carpetas", "Lecteurs et dossiers", "Laufwerke und Ordner", "Unidades e pastas", "Диски и папки", "Drive dan folder"],
        K::Refresh => ["Refresh", "Làm mới", "刷新", "更新", "새로 고침", "Actualizar", "Actualiser", "Aktualisieren", "Atualizar", "Обновить", "Segarkan"],
        K::BrowseSend => ["Send", "Gửi", "发送", "送信", "보내기", "Enviar", "Envoyer", "Senden", "Enviar", "Отправить", "Kirim"],
        K::BrowseGet => ["Get", "Lấy về", "获取", "取得", "가져오기", "Traer", "Récupérer", "Holen", "Obter", "Получить", "Ambil"],
        K::BrowseMore => ["Only {0} entries are shown.", "Chỉ hiện {0} mục.", "仅显示 {0} 项。", "{0} 件のみ表示しています。", "{0}개 항목만 표시됩니다.", "Solo se muestran {0} elementos.", "Seuls {0} éléments sont affichés.", "Es werden nur {0} Einträge angezeigt.", "Apenas {0} itens são exibidos.", "Показаны только {0} элементов.", "Hanya {0} item yang ditampilkan."],
        K::Rejected => ["Rejected", "Bị từ chối", "被拒绝", "拒否されました", "거부됨", "Rechazado", "Refusé", "Abgelehnt", "Recusado", "Отклонено", "Ditolak"],
        K::WebrtcError => ["WebRTC error: {0}", "Lỗi WebRTC: {0}", "WebRTC 错误：{0}", "WebRTC エラー: {0}", "WebRTC 오류: {0}", "Error de WebRTC: {0}", "Erreur WebRTC : {0}", "WebRTC-Fehler: {0}", "Erro de WebRTC: {0}", "Ошибка WebRTC: {0}", "Kesalahan WebRTC: {0}"],
        K::SetupError => ["Connection setup failed: {0}", "Lỗi thiết lập kết nối: {0}", "建立连接失败：{0}", "接続の確立に失敗しました: {0}", "연결 설정 실패: {0}", "Error al establecer la conexión: {0}", "Échec de l'établissement de la connexion : {0}", "Verbindungsaufbau fehlgeschlagen: {0}", "Falha ao estabelecer a conexão: {0}", "Не удалось установить соединение: {0}", "Gagal membuat koneksi: {0}"],
        K::PeerLeft => ["The partner disconnected", "Đối tác đã ngắt kết nối", "对方已断开连接", "相手が切断しました", "상대방이 연결을 끊었습니다", "El otro equipo se desconectó", "Le partenaire s'est déconnecté", "Der Partner hat die Verbindung getrennt", "O parceiro se desconectou", "Партнёр отключился", "Mitra telah memutuskan koneksi"],
        K::PeerBusy => ["The partner is in another session", "Máy đối tác đang trong một phiên khác", "对方正在另一个会话中", "相手は別のセッション中です", "상대방이 다른 세션 중입니다", "El otro equipo está en otra sesión", "Le partenaire est dans une autre session", "Der Partner ist in einer anderen Sitzung", "O parceiro está em outra sessão", "Партнёр в другом сеансе", "Mitra sedang dalam sesi lain"],
        K::Locked => ["Too many wrong passwords, try again in 1 minute", "Sai mật khẩu quá nhiều lần, thử lại sau 1 phút", "密码错误次数过多，请 1 分钟后再试", "パスワードの誤りが多すぎます。1 分後に再試行してください", "비밀번호 오류가 너무 많습니다. 1분 후 다시 시도하세요", "Demasiadas contraseñas incorrectas, inténtalo de nuevo en 1 minuto", "Trop de mots de passe incorrects, réessayez dans 1 minute", "Zu viele falsche Passwörter, bitte in 1 Minute erneut versuchen", "Muitas senhas incorretas, tente novamente em 1 minuto", "Слишком много неверных паролей, повторите через 1 минуту", "Terlalu banyak kata sandi salah, coba lagi dalam 1 menit"],
        K::BadPassword => ["Wrong password", "Sai mật khẩu", "密码错误", "パスワードが違います", "비밀번호가 틀렸습니다", "Contraseña incorrecta", "Mot de passe incorrect", "Falsches Passwort", "Senha incorreta", "Неверный пароль", "Kata sandi salah"],
        K::Offline => ["ID not found or offline", "ID không tồn tại hoặc đang offline", "ID 不存在或不在线", "ID が存在しないかオフラインです", "ID가 없거나 오프라인입니다", "El ID no existe o está desconectado", "ID introuvable ou hors ligne", "ID existiert nicht oder ist offline", "O ID não existe ou está offline", "ID не найден или не в сети", "ID tidak ditemukan atau sedang offline"],
        K::RateLimited => ["Too many attempts, try again in 1 minute", "Thao tác quá nhanh, thử lại sau 1 phút", "尝试次数过多，请 1 分钟后再试", "試行回数が多すぎます。1 分後に再試行してください", "시도 횟수가 너무 많습니다. 1분 후 다시 시도하세요", "Demasiados intentos, inténtalo de nuevo en 1 minuto", "Trop de tentatives, réessayez dans 1 minute", "Zu viele Versuche, in 1 Minute erneut versuchen", "Muitas tentativas, tente novamente em 1 minuto", "Слишком много попыток, повторите через 1 минуту", "Terlalu banyak percobaan, coba lagi dalam 1 menit"],
        K::Replaced => ["This ID is now used by another Uniview window. Close it, then press \"Save and reconnect\" in the server settings", "ID này đang được một cửa sổ Uniview khác sử dụng. Hãy đóng cửa sổ đó rồi bấm \"Lưu và kết nối lại\" trong cài đặt máy chủ", "此 ID 正被另一个 Uniview 窗口使用。请关闭该窗口，然后在服务器设置中点击“保存并重新连接”", "この ID は別の Uniview ウィンドウで使用中です。そのウィンドウを閉じ、サーバー設定の「保存して再接続」を押してください", "이 ID는 다른 Uniview 창에서 사용 중입니다. 그 창을 닫고 서버 설정에서 \"저장 후 다시 연결\"을 누르세요", "Otra ventana de Uniview está usando este ID. Ciérrala y pulsa \"Guardar y reconectar\" en la configuración del servidor", "Cet ID est utilisé par une autre fenêtre Uniview. Fermez-la, puis cliquez sur « Enregistrer et reconnecter » dans les paramètres du serveur", "Diese ID wird von einem anderen Uniview-Fenster verwendet. Schließen Sie es und klicken Sie in den Servereinstellungen auf „Speichern und neu verbinden“", "Este ID está sendo usado por outra janela do Uniview. Feche-a e clique em \"Salvar e reconectar\" nas configurações do servidor", "Этот ID используется другим окном Uniview. Закройте его и нажмите «Сохранить и переподключиться» в настройках сервера", "ID ini sedang dipakai jendela Uniview lain. Tutup jendela itu, lalu tekan \"Simpan dan hubungkan ulang\" di pengaturan server"],
        K::Denied => ["The partner declined the connection", "Đối tác đã từ chối kết nối", "对方拒绝了连接", "相手が接続を拒否しました", "상대방이 연결을 거부했습니다", "El otro equipo rechazó la conexión", "Le partenaire a refusé la connexion", "Der Partner hat die Verbindung abgelehnt", "O parceiro recusou a conexão", "Партнёр отклонил подключение", "Mitra menolak koneksi"],
        K::NoAnswer => ["Nobody answered on the partner's computer", "Không có ai trả lời ở máy đối tác", "对方电脑无人应答", "相手のコンピューターで応答がありませんでした", "상대방 컴퓨터에서 응답이 없습니다", "Nadie respondió en el otro equipo", "Personne n'a répondu sur l'ordinateur du partenaire", "Am Computer des Partners hat niemand geantwortet", "Ninguém respondeu no computador do parceiro", "На компьютере партнёра никто не ответил", "Tidak ada yang menjawab di komputer mitra"],
        K::WaitAccept => ["Waiting for the partner to accept…", "Đang chờ đối tác đồng ý…", "正在等待对方接受…", "相手の承認を待っています…", "상대방의 수락을 기다리는 중…", "Esperando a que el otro equipo acepte…", "En attente de l'accord du partenaire…", "Warten auf die Zustimmung des Partners…", "Aguardando o parceiro aceitar…", "Ожидание согласия партнёра…", "Menunggu mitra menyetujui…"],
        K::AskTitle => ["{0} wants to connect to this computer", "{0} muốn kết nối tới máy này", "{0} 想要连接到此电脑", "{0} がこのコンピューターへの接続を求めています", "{0}에서 이 컴퓨터에 연결하려고 합니다", "{0} quiere conectarse a este equipo", "{0} veut se connecter à cet ordinateur", "{0} möchte sich mit diesem Computer verbinden", "{0} quer se conectar a este computador", "{0} хочет подключиться к этому компьютеру", "{0} ingin terhubung ke komputer ini"],
        K::AskWarning => ["Only allow people you know. Banks, the police and tech companies never ask for this.", "Chỉ cho phép người bạn quen biết. Ngân hàng, công an hay công ty công nghệ không bao giờ yêu cầu việc này.", "仅允许您认识的人。银行、警方和科技公司绝不会提出此要求。", "知っている人だけを許可してください。銀行、警察、IT 企業がこれを求めることはありません。", "아는 사람만 허용하세요. 은행, 경찰, 기술 회사는 절대 이런 요청을 하지 않습니다.", "Permite solo a personas que conozcas. Los bancos, la policía y las empresas tecnológicas nunca piden esto.", "N'autorisez que des personnes que vous connaissez. Les banques, la police et les entreprises informatiques ne demandent jamais cela.", "Erlauben Sie dies nur Personen, die Sie kennen. Banken, Polizei und Technikfirmen verlangen das nie.", "Permita apenas pessoas que você conhece. Bancos, polícia e empresas de tecnologia nunca pedem isso.", "Разрешайте только тем, кого знаете. Банки, полиция и ИТ-компании никогда об этом не просят.", "Izinkan hanya orang yang Anda kenal. Bank, polisi, dan perusahaan teknologi tidak pernah meminta ini."],
        K::AskControl => ["Allow control", "Cho phép điều khiển", "允许控制", "操作を許可", "제어 허용", "Permitir control", "Autoriser le contrôle", "Steuerung erlauben", "Permitir controle", "Разрешить управление", "Izinkan kontrol"],
        K::AskView => ["View only", "Chỉ xem", "仅查看", "表示のみ", "보기만", "Solo ver", "Voir seulement", "Nur ansehen", "Somente ver", "Только просмотр", "Hanya lihat"],
        K::AskDeny => ["Deny", "Từ chối", "拒绝", "拒否", "거부", "Rechazar", "Refuser", "Ablehnen", "Recusar", "Отклонить", "Tolak"],
        K::AskSetting => ["Ask me before someone connects", "Hỏi tôi trước khi có người kết nối", "有人连接前先询问我", "接続の前に確認する", "누군가 연결하기 전에 나에게 묻기", "Preguntarme antes de que alguien se conecte", "Me demander avant toute connexion", "Vor jeder Verbindung nachfragen", "Perguntar antes de alguém se conectar", "Спрашивать меня перед подключением", "Tanya saya sebelum ada yang terhubung"],
        K::RotateSetting => ["New password after each session", "Đổi mật khẩu sau mỗi phiên", "每次会话后更换密码", "セッションごとにパスワードを変更", "세션이 끝날 때마다 새 비밀번호", "Nueva contraseña después de cada sesión", "Nouveau mot de passe après chaque session", "Neues Passwort nach jeder Sitzung", "Nova senha após cada sessão", "Новый пароль после каждого сеанса", "Kata sandi baru setelah setiap sesi"],
        K::Smooth => ["Smooth", "Mượt", "流畅", "なめらか", "부드럽게", "Fluido", "Fluide", "Flüssig", "Fluido", "Плавно", "Lancar"],
        K::Sharp => ["Sharp", "Nét", "清晰", "くっきり", "선명하게", "Nítido", "Net", "Scharf", "Nítido", "Чётко", "Tajam"],
        K::SendFile => ["Send file", "Gửi tệp", "发送文件", "ファイルを送信", "파일 보내기", "Enviar archivo", "Envoyer un fichier", "Datei senden", "Enviar arquivo", "Отправить файл", "Kirim file"],
        K::Files => ["Files", "Tệp", "文件", "ファイル", "파일", "Archivos", "Fichiers", "Dateien", "Arquivos", "Файлы", "File"],
        K::AllowFiles => ["Let the other side send me files", "Cho phép bên kia gửi tệp cho tôi", "允许对方向我发送文件", "相手からのファイル受信を許可", "상대방의 파일 전송 허용", "Permitir que me envíen archivos", "Autoriser l'autre à m'envoyer des fichiers", "Dateien von der Gegenseite annehmen", "Permitir que me enviem arquivos", "Разрешить отправлять мне файлы", "Izinkan pihak lain mengirimi saya file"],
        K::FileAccept => ["Receive", "Nhận", "接收", "受信", "받기", "Recibir", "Recevoir", "Annehmen", "Receber", "Принять", "Terima"],
        K::Cancel => ["Cancel", "Hủy", "取消", "キャンセル", "취소", "Cancelar", "Annuler", "Abbrechen", "Cancelar", "Отмена", "Batal"],
        K::OpenFolder => ["Open folder", "Mở thư mục", "打开文件夹", "フォルダーを開く", "폴더 열기", "Abrir carpeta", "Ouvrir le dossier", "Ordner öffnen", "Abrir pasta", "Открыть папку", "Buka folder"],
        K::ClearList => ["Clear list", "Xóa danh sách", "清空列表", "一覧を消去", "목록 지우기", "Vaciar lista", "Vider la liste", "Liste leeren", "Limpar lista", "Очистить список", "Bersihkan daftar"],
        K::FsAsking => ["The other side wants to send you this file", "Bên kia muốn gửi cho bạn tệp này", "对方想发送此文件给您", "相手がこのファイルを送ろうとしています", "상대방이 이 파일을 보내려고 합니다", "Quieren enviarle este archivo", "L'autre souhaite vous envoyer ce fichier", "Die Gegenseite möchte Ihnen diese Datei senden", "Querem enviar este arquivo para você", "Вам хотят отправить этот файл", "Pihak lain ingin mengirim file ini"],
        K::FsWaiting => ["Waiting for the other side", "Đang chờ bên kia", "正在等待对方", "相手を待っています", "상대방을 기다리는 중", "Esperando a la otra parte", "En attente de l'autre côté", "Warten auf die Gegenseite", "Aguardando o outro lado", "Ожидание другой стороны", "Menunggu pihak lain"],
        K::FsPaused => ["Paused, continues after reconnecting", "Tạm dừng, sẽ tiếp tục khi nối lại", "已暂停，重新连接后继续", "一時停止中（再接続後に再開）", "일시 중지됨, 다시 연결되면 계속됩니다", "En pausa, continuará al reconectar", "En pause, reprise après reconnexion", "Pausiert, wird nach dem Verbinden fortgesetzt", "Pausado, continua ao reconectar", "Пауза, продолжится после подключения", "Dijeda, lanjut setelah tersambung"],
        K::FsDone => ["Done", "Xong", "完成", "完了", "완료", "Listo", "Terminé", "Fertig", "Concluído", "Готово", "Selesai"],
        K::FsRefused => ["Refused", "Bị từ chối", "被拒绝", "拒否されました", "거부됨", "Rechazado", "Refusé", "Abgelehnt", "Recusado", "Отклонено", "Ditolak"],
        K::FsCancelled => ["Cancelled", "Đã hủy", "已取消", "キャンセルしました", "취소됨", "Cancelado", "Annulé", "Abgebrochen", "Cancelado", "Отменено", "Dibatalkan"],
        K::FsFailed => ["Failed: {0}", "Lỗi: {0}", "失败：{0}", "失敗: {0}", "실패: {0}", "Error: {0}", "Échec : {0}", "Fehler: {0}", "Falha: {0}", "Ошибка: {0}", "Gagal: {0}"],
        K::NoFolders => ["Folders cannot be sent. Please compress the folder first.", "Chưa gửi được thư mục. Hãy nén thư mục lại trước.", "无法发送文件夹，请先压缩。", "フォルダーは送信できません。先に圧縮してください。", "폴더는 보낼 수 없습니다. 먼저 압축하세요.", "No se pueden enviar carpetas. Comprímala primero.", "Impossible d'envoyer un dossier. Compressez-le d'abord.", "Ordner können nicht gesendet werden. Bitte zuerst komprimieren.", "Não é possível enviar pastas. Compacte a pasta primeiro.", "Папки отправить нельзя. Сначала сожмите папку.", "Folder tidak bisa dikirim. Kompres dulu foldernya."],
        K::DropHere => ["Drop files to send them", "Thả tệp vào đây để gửi", "拖放文件即可发送", "ドロップしてファイルを送信", "파일을 놓으면 전송됩니다", "Suelte los archivos para enviarlos", "Déposez les fichiers pour les envoyer", "Dateien zum Senden ablegen", "Solte os arquivos para enviá-los", "Отпустите файлы, чтобы отправить", "Lepaskan file untuk mengirim"],
        K::Keys => ["Keys", "Phím", "按键", "キー", "키", "Teclas", "Touches", "Tasten", "Teclas", "Клавиши", "Tombol"],
        K::SystemKeys => ["Send system keys (Windows, Alt+Tab…)", "Gửi phím hệ thống (Windows, Alt+Tab…)", "发送系统按键（Windows、Alt+Tab…）", "システムキーを送信（Windows、Alt+Tab…）", "시스템 키 보내기 (Windows, Alt+Tab…)", "Enviar teclas del sistema (Windows, Alt+Tab…)", "Envoyer les touches système (Windows, Alt+Tab…)", "Systemtasten senden (Windows, Alt+Tab…)", "Enviar teclas do sistema (Windows, Alt+Tab…)", "Отправлять системные клавиши (Windows, Alt+Tab…)", "Kirim tombol sistem (Windows, Alt+Tab…)"],
        K::SystemKeysHint => ["On/off: Ctrl+Alt+Shift+X", "Bật/tắt: Ctrl+Alt+Shift+X", "开/关：Ctrl+Alt+Shift+X", "オン/オフ: Ctrl+Alt+Shift+X", "켜기/끄기: Ctrl+Alt+Shift+X", "Activar/desactivar: Ctrl+Alt+Shift+X", "Activer/désactiver : Ctrl+Alt+Shift+X", "Ein/aus: Ctrl+Alt+Shift+X", "Ligar/desligar: Ctrl+Alt+Shift+X", "Вкл./выкл.: Ctrl+Alt+Shift+X", "Aktif/nonaktif: Ctrl+Alt+Shift+X"],
        K::CadHint => ["Windows does not let apps press Ctrl+Alt+Del", "Windows không cho ứng dụng bấm Ctrl+Alt+Del", "Windows 不允许应用按下 Ctrl+Alt+Del", "Windows ではアプリから Ctrl+Alt+Del を押せません", "Windows에서는 앱이 Ctrl+Alt+Del을 누를 수 없습니다", "Windows no permite que las aplicaciones pulsen Ctrl+Alt+Del", "Windows n'autorise pas les applications à presser Ctrl+Alt+Del", "Windows erlaubt Apps nicht, Strg+Alt+Entf zu drücken", "O Windows não permite que apps pressionem Ctrl+Alt+Del", "Windows не разрешает приложениям нажимать Ctrl+Alt+Del", "Windows tidak mengizinkan aplikasi menekan Ctrl+Alt+Del"],
        K::ViewOnly => ["View only", "Chỉ xem", "仅查看", "閲覧のみ", "보기 전용", "Solo ver", "Lecture seule", "Nur ansehen", "Somente visualização", "Только просмотр", "Hanya lihat"],
        K::ScreenN => ["Screen {0}", "Màn hình {0}", "屏幕 {0}", "画面 {0}", "화면 {0}", "Pantalla {0}", "Écran {0}", "Bildschirm {0}", "Tela {0}", "Экран {0}", "Layar {0}"],
        K::NotVerified => ["The connection was stopped: the identity of the other computer could not be verified. Someone may be interfering.", "Đã dừng kết nối: không xác minh được máy bên kia. Có thể có người đang can thiệp.", "连接已停止：无法验证对方电脑的身份，可能有人在干扰。", "接続を中止しました：相手のコンピューターを確認できません。第三者が介入している可能性があります。", "연결이 중지되었습니다: 상대 컴퓨터를 확인할 수 없습니다. 누군가 개입하고 있을 수 있습니다.", "Conexión detenida: no se pudo verificar la identidad del otro equipo. Puede que alguien esté interfiriendo.", "Connexion interrompue : l'identité de l'autre ordinateur n'a pas pu être vérifiée. Quelqu'un interfère peut-être.", "Verbindung abgebrochen: Die Identität des anderen Computers konnte nicht geprüft werden. Möglicherweise greift jemand ein.", "Conexão interrompida: não foi possível verificar o outro computador. Alguém pode estar interferindo.", "Соединение прервано: не удалось проверить другой компьютер. Возможно, кто-то вмешивается.", "Koneksi dihentikan: komputer lain tidak dapat diverifikasi. Mungkin ada yang mengganggu."],
        K::OldHostTitle => ["The other computer uses an old version", "Máy bên kia dùng phiên bản cũ", "对方电脑使用旧版本", "相手のコンピューターは古いバージョンです", "상대 컴퓨터가 이전 버전을 사용합니다", "El otro equipo usa una versión antigua", "L'autre ordinateur utilise une ancienne version", "Der andere Computer verwendet eine alte Version", "O outro computador usa uma versão antiga", "На другом компьютере старая версия", "Komputer lain memakai versi lama"],
        K::OldHostWarning => ["To connect, the password has to be sent in a way that the Uniview server can read. It is safer to update Uniview there first.", "Để kết nối, mật khẩu phải được gửi theo cách máy chủ Uniview đọc được. An toàn hơn là cập nhật Uniview ở máy đó trước.", "要连接，必须以 Uniview 服务器可读取的方式发送密码。更安全的做法是先更新对方的 Uniview。", "接続するには、Uniview サーバーが読める形でパスワードを送信する必要があります。先に相手の Uniview を更新する方が安全です。", "연결하려면 Uniview 서버가 읽을 수 있는 방식으로 비밀번호를 보내야 합니다. 먼저 상대방의 Uniview를 업데이트하는 것이 더 안전합니다.", "Para conectar, la contraseña debe enviarse de forma que el servidor de Uniview puede leerla. Es más seguro actualizar antes Uniview allí.", "Pour se connecter, le mot de passe doit être envoyé sous une forme lisible par le serveur Uniview. Il est plus sûr de mettre d'abord Uniview à jour là-bas.", "Zum Verbinden muss das Passwort so gesendet werden, dass der Uniview-Server es lesen kann. Sicherer ist es, Uniview dort zuerst zu aktualisieren.", "Para conectar, a senha precisa ser enviada de um modo que o servidor do Uniview consegue ler. É mais seguro atualizar o Uniview lá primeiro.", "Для подключения пароль придётся отправить в виде, доступном серверу Uniview. Безопаснее сначала обновить там Uniview.", "Untuk terhubung, kata sandi harus dikirim dengan cara yang dapat dibaca server Uniview. Lebih aman memperbarui Uniview di sana dulu."],
        K::OldHostGo => ["Connect anyway", "Vẫn kết nối", "仍然连接", "それでも接続", "그래도 연결", "Conectar de todos modos", "Se connecter quand même", "Trotzdem verbinden", "Conectar mesmo assim", "Всё равно подключиться", "Tetap hubungkan"],
        K::OldViewer => ["They use an old version: the Uniview server was able to read the password.", "Họ dùng phiên bản cũ: máy chủ Uniview đã có thể đọc được mật khẩu.", "对方使用旧版本：Uniview 服务器可以读取密码。", "相手は古いバージョンです：Uniview サーバーがパスワードを読める状態でした。", "상대방이 이전 버전을 사용합니다: Uniview 서버가 비밀번호를 읽을 수 있었습니다.", "Usan una versión antigua: el servidor de Uniview pudo leer la contraseña.", "Ancienne version en face : le serveur Uniview a pu lire le mot de passe.", "Dort läuft eine alte Version: Der Uniview-Server konnte das Passwort lesen.", "Eles usam uma versão antiga: o servidor do Uniview conseguiu ler a senha.", "У них старая версия: сервер Uniview мог прочитать пароль.", "Mereka memakai versi lama: server Uniview dapat membaca kata sandi."],
        K::StConnecting => ["Establishing connection…", "Đang thiết lập kết nối…", "正在建立连接…", "接続を確立しています…", "연결 설정 중…", "Estableciendo conexión…", "Établissement de la connexion…", "Verbindung wird aufgebaut…", "Estabelecendo conexão…", "Установка соединения…", "Membuat koneksi…"],
        K::StConnected => ["Connected", "Đã kết nối", "已连接", "接続済み", "연결됨", "Conectado", "Connecté", "Verbunden", "Conectado", "Подключено", "Terhubung"],
        K::StRelayed => ["Connected through a relay server", "Đã kết nối qua máy chủ chuyển tiếp", "已通过中继服务器连接", "中継サーバー経由で接続済み", "중계 서버를 통해 연결됨", "Conectado a través de un servidor de retransmisión", "Connecté via un serveur relais", "Über einen Relay-Server verbunden", "Conectado através de um servidor de retransmissão", "Подключено через сервер-ретранслятор", "Terhubung melalui server relai"],
        K::Failed => ["Uniview has to stop because of an error:\n\n{0}\n\nDetails are in {1}", "Uniview phải dừng vì gặp lỗi:\n\n{0}\n\nChi tiết nằm trong {1}", "Uniview 因出错必须停止：\n\n{0}\n\n详细信息见 {1}", "エラーのため Uniview を終了します：\n\n{0}\n\n詳細は {1} にあります", "오류로 인해 Uniview를 종료해야 합니다:\n\n{0}\n\n자세한 내용은 {1}에 있습니다", "Uniview tiene que cerrarse por un error:\n\n{0}\n\nLos detalles están en {1}", "Uniview doit s'arrêter à cause d'une erreur :\n\n{0}\n\nLes détails sont dans {1}", "Uniview muss wegen eines Fehlers beendet werden:\n\n{0}\n\nEinzelheiten stehen in {1}", "O Uniview precisa fechar por causa de um erro:\n\n{0}\n\nOs detalhes estão em {1}", "Uniview должен закрыться из-за ошибки:\n\n{0}\n\nПодробности в {1}", "Uniview harus berhenti karena terjadi kesalahan:\n\n{0}\n\nRinciannya ada di {1}"],
        K::NoGraphics => ["Uniview needs OpenGL 2.0 or later. Install or update the graphics driver.", "Uniview cần OpenGL 2.0 trở lên. Hãy cài hoặc cập nhật driver card màn hình.", "Uniview 需要 OpenGL 2.0 或更高版本。请安装或更新显卡驱动程序。", "Uniview には OpenGL 2.0 以降が必要です。グラフィックドライバーをインストールまたは更新してください。", "Uniview에는 OpenGL 2.0 이상이 필요합니다. 그래픽 드라이버를 설치하거나 업데이트하세요.", "Uniview necesita OpenGL 2.0 o posterior. Instala o actualiza el controlador de la tarjeta gráfica.", "Uniview nécessite OpenGL 2.0 ou plus récent. Installez ou mettez à jour le pilote graphique.", "Uniview benötigt OpenGL 2.0 oder neuer. Installieren oder aktualisieren Sie den Grafiktreiber.", "O Uniview precisa do OpenGL 2.0 ou posterior. Instale ou atualize o driver de vídeo.", "Для Uniview нужен OpenGL 2.0 или новее. Установите или обновите драйвер видеокарты.", "Uniview memerlukan OpenGL 2.0 atau lebih baru. Pasang atau perbarui driver kartu grafis."],
        K::StUnstable => ["Connection unstable…", "Kết nối chập chờn…", "连接不稳定…", "接続が不安定です…", "연결이 불안정합니다…", "Conexión inestable…", "Connexion instable…", "Verbindung instabil…", "Conexão instável…", "Нестабильное соединение…", "Koneksi tidak stabil…"],
        K::NoDirect => ["Can't connect directly to the partner (a TURN server may be needed)", "Không thể kết nối trực tiếp tới đối tác (có thể cần TURN server)", "无法直接连接到对方（可能需要 TURN 服务器）", "相手に直接接続できません（TURN サーバーが必要な場合があります）", "상대방에 직접 연결할 수 없습니다 (TURN 서버가 필요할 수 있음)", "No se puede conectar directamente con el otro equipo (puede requerir un servidor TURN)", "Impossible de se connecter directement au partenaire (un serveur TURN peut être nécessaire)", "Keine direkte Verbindung zum Partner möglich (evtl. TURN-Server nötig)", "Não é possível conectar diretamente ao parceiro (pode ser necessário um servidor TURN)", "Не удаётся подключиться к партнёру напрямую (может потребоваться TURN-сервер)", "Tidak dapat terhubung langsung ke mitra (mungkin perlu server TURN)"],
        K::InOtherSession => ["Already in another session", "Đang trong một phiên khác", "已在另一个会话中", "別のセッション中です", "이미 다른 세션 중입니다", "Ya estás en otra sesión", "Déjà dans une autre session", "Bereits in einer anderen Sitzung", "Já está em outra sessão", "Уже идёт другой сеанс", "Sedang dalam sesi lain"],
        K::Timeout => ["No response (timed out)", "Hết thời gian chờ phản hồi", "等待响应超时", "応答がありません（タイムアウト）", "응답 시간 초과", "Sin respuesta (tiempo agotado)", "Pas de réponse (délai dépassé)", "Keine Antwort (Zeitüberschreitung)", "Sem resposta (tempo esgotado)", "Нет ответа (истекло время ожидания)", "Tidak ada respons (waktu habis)"],
        K::FindingServer => ["Looking for server…", "Đang tìm máy chủ…", "正在查找服务器…", "サーバーを検索しています…", "서버를 찾는 중…", "Buscando servidor…", "Recherche du serveur…", "Server wird gesucht…", "Procurando servidor…", "Поиск сервера…", "Mencari server…"],
        K::ConnectingTo => ["Connecting to {0}…", "Đang kết nối {0}…", "正在连接 {0}…", "{0} に接続しています…", "{0}에 연결 중…", "Conectando a {0}…", "Connexion à {0}…", "Verbinde mit {0}…", "Conectando a {0}…", "Подключение к {0}…", "Menghubungkan ke {0}…"],
        K::ServerFail => ["Can't reach the server ({0}), retrying in {1}s", "Không kết nối được máy chủ ({0}), thử lại sau {1}s", "无法连接服务器（{0}），{1} 秒后重试", "サーバーに接続できません（{0}）。{1} 秒後に再試行します", "서버에 연결할 수 없습니다 ({0}). {1}초 후 다시 시도합니다", "No se puede conectar al servidor ({0}), reintentando en {1} s", "Impossible de joindre le serveur ({0}), nouvel essai dans {1} s", "Server nicht erreichbar ({0}), neuer Versuch in {1} s", "Não foi possível conectar ao servidor ({0}), tentando novamente em {1} s", "Не удаётся подключиться к серверу ({0}), повтор через {1} с", "Tidak dapat terhubung ke server ({0}), mencoba lagi dalam {1} dtk"],
        K::ServerNoResp => ["Server not responding, retrying in {0}s", "Máy chủ không phản hồi, thử lại sau {0}s", "服务器无响应，{0} 秒后重试", "サーバーが応答しません。{0} 秒後に再試行します", "서버가 응답하지 않습니다. {0}초 후 다시 시도합니다", "El servidor no responde, reintentando en {0} s", "Le serveur ne répond pas, nouvel essai dans {0} s", "Server antwortet nicht, neuer Versuch in {0} s", "O servidor não responde, tentando novamente em {0} s", "Сервер не отвечает, повтор через {0} с", "Server tidak merespons, mencoba lagi dalam {0} dtk"],
        K::ServerLost => ["Lost connection to server, retrying…", "Mất kết nối máy chủ, đang thử lại…", "与服务器的连接已断开，正在重试…", "サーバーとの接続が切れました。再試行しています…", "서버 연결이 끊어졌습니다. 다시 시도하는 중…", "Se perdió la conexión con el servidor, reintentando…", "Connexion au serveur perdue, nouvel essai…", "Verbindung zum Server verloren, neuer Versuch…", "Conexão com o servidor perdida, tentando novamente…", "Соединение с сервером потеряно, повтор…", "Koneksi ke server terputus, mencoba lagi…"],
        K::Reconnecting => ["Reconnecting…", "Đang kết nối lại…", "正在重新连接…", "再接続しています…", "다시 연결하는 중…", "Reconectando…", "Reconnexion…", "Verbindung wird wiederhergestellt…", "Reconectando…", "Переподключение…", "Menghubungkan ulang…"],
        K::Starting => ["Starting…", "Đang khởi động…", "正在启动…", "起動しています…", "시작하는 중…", "Iniciando…", "Démarrage…", "Wird gestartet…", "Iniciando…", "Запуск…", "Memulai…"],
        K::IdMust9 => ["The ID must have 9 digits", "ID phải gồm 9 chữ số", "ID 必须是 9 位数字", "ID は 9 桁の数字です", "ID는 9자리 숫자여야 합니다", "El ID debe tener 9 dígitos", "L'ID doit comporter 9 chiffres", "Die ID muss 9 Ziffern haben", "O ID deve ter 9 dígitos", "ID должен состоять из 9 цифр", "ID harus 9 digit"],
        K::NotSelf => ["You can't connect to yourself", "Không thể tự kết nối vào chính mình", "不能连接到自己", "自分自身には接続できません", "자기 자신에게는 연결할 수 없습니다", "No puedes conectarte a ti mismo", "Vous ne pouvez pas vous connecter à vous-même", "Sie können sich nicht mit sich selbst verbinden", "Você não pode se conectar a si mesmo", "Нельзя подключиться к самому себе", "Tidak dapat terhubung ke diri sendiri"],
        K::NoServer => ["Not connected to the server yet", "Chưa kết nối được máy chủ", "尚未连接到服务器", "まだサーバーに接続されていません", "아직 서버에 연결되지 않았습니다", "Aún no hay conexión con el servidor", "Pas encore connecté au serveur", "Noch nicht mit dem Server verbunden", "Ainda não conectado ao servidor", "Нет подключения к серверу", "Belum terhubung ke server"],
        K::Tagline => ["Remote desktop · free · open source", "Điều khiển máy tính từ xa · miễn phí · mã nguồn mở", "远程桌面 · 免费 · 开源", "リモートデスクトップ · 無料 · オープンソース", "원격 데스크톱 · 무료 · 오픈 소스", "Escritorio remoto · gratis · código abierto", "Bureau à distance · gratuit · open source", "Fernsteuerung · kostenlos · Open Source", "Área de trabalho remota · grátis · código aberto", "Удалённый рабочий стол · бесплатно · открытый код", "Desktop jarak jauh · gratis · sumber terbuka"],
        K::AllowTitle => ["Allow remote control", "Cho phép điều khiển", "允许远程控制", "リモート操作を許可", "원격 제어 허용", "Permitir control remoto", "Autoriser le contrôle à distance", "Fernsteuerung erlauben", "Permitir controle remoto", "Разрешить управление", "Izinkan kendali jarak jauh"],
        K::AllowDesc => ["Give this ID and password to the person helping you.", "Gửi ID và mật khẩu này cho người hỗ trợ bạn.", "将此 ID 和密码发给协助你的人。", "この ID とパスワードをサポートする人に伝えてください。", "이 ID와 비밀번호를 도와줄 사람에게 알려 주세요.", "Comparte este ID y contraseña con quien te ayuda.", "Communiquez cet ID et ce mot de passe à la personne qui vous aide.", "Geben Sie diese ID und dieses Passwort an Ihren Helfer weiter.", "Envie este ID e senha para quem vai ajudar você.", "Сообщите этот ID и пароль тому, кто вам помогает.", "Berikan ID dan kata sandi ini kepada orang yang membantu Anda."],
        K::YourId => ["YOUR ID", "ID CỦA BẠN", "你的 ID", "あなたの ID", "내 ID", "TU ID", "VOTRE ID", "IHRE ID", "SEU ID", "ВАШ ID", "ID ANDA"],
        K::PasswordLabel => ["PASSWORD", "MẬT KHẨU", "密码", "パスワード", "비밀번호", "CONTRASEÑA", "MOT DE PASSE", "PASSWORT", "SENHA", "ПАРОЛЬ", "KATA SANDI"],
        K::NewPw => ["New", "Đổi", "更换", "変更", "변경", "Cambiar", "Changer", "Neu", "Trocar", "Сменить", "Ganti"],
        K::NewPwHint => ["Generate a new password", "Tạo mật khẩu mới", "生成新密码", "新しいパスワードを生成", "새 비밀번호 생성", "Generar una nueva contraseña", "Générer un nouveau mot de passe", "Neues Passwort erzeugen", "Gerar nova senha", "Создать новый пароль", "Buat kata sandi baru"],
        K::AllowControl => ["Allow mouse and keyboard control (unchecked = view only)", "Cho phép điều khiển chuột và bàn phím (bỏ chọn = chỉ xem)", "允许控制鼠标和键盘（不勾选 = 仅查看）", "マウスとキーボードの操作を許可（オフ = 表示のみ）", "마우스와 키보드 제어 허용 (해제 = 보기 전용)", "Permitir control del ratón y teclado (desmarcado = solo ver)", "Autoriser le contrôle souris et clavier (décoché = affichage seul)", "Maus- und Tastatursteuerung erlauben (aus = nur ansehen)", "Permitir controle do mouse e teclado (desmarcado = só visualizar)", "Разрешить управление мышью и клавиатурой (выкл. = только просмотр)", "Izinkan kendali mouse dan keyboard (tidak dicentang = hanya melihat)"],
        K::MacPerm => ["macOS: grant Screen Recording and Accessibility permissions to Uniview.", "macOS: cần cấp quyền Screen Recording và Accessibility cho Uniview.", "macOS：请为 Uniview 授予“屏幕录制”和“辅助功能”权限。", "macOS: Uniview に「画面収録」と「アクセシビリティ」の権限を与えてください。", "macOS: Uniview에 화면 기록 및 손쉬운 사용 권한을 허용하세요.", "macOS: concede a Uniview los permisos de Grabación de pantalla y Accesibilidad.", "macOS : accordez à Uniview les autorisations Enregistrement de l'écran et Accessibilité.", "macOS: Erteilen Sie Uniview die Berechtigungen Bildschirmaufnahme und Bedienungshilfen.", "macOS: conceda ao Uniview as permissões de Gravação de Tela e Acessibilidade.", "macOS: разрешите Uniview «Запись экрана» и «Универсальный доступ».", "macOS: berikan izin Perekaman Layar dan Aksesibilitas untuk Uniview."],
        K::Wayland => ["You are on Wayland: log in with \"Ubuntu on Xorg\" to allow remote control.", "Đang dùng Wayland: hãy đăng nhập bằng \"Ubuntu on Xorg\" để được điều khiển.", "当前为 Wayland：请使用“Ubuntu on Xorg”登录以允许远程控制。", "Wayland を使用中です。リモート操作には「Ubuntu on Xorg」でログインしてください。", "Wayland 사용 중: 원격 제어를 허용하려면 \"Ubuntu on Xorg\"로 로그인하세요.", "Estás en Wayland: inicia sesión con \"Ubuntu on Xorg\" para permitir el control remoto.", "Vous êtes sous Wayland : connectez-vous avec « Ubuntu on Xorg » pour autoriser le contrôle.", "Sie nutzen Wayland: Melden Sie sich mit \"Ubuntu on Xorg\" an, um Fernsteuerung zu erlauben.", "Você está no Wayland: entre com \"Ubuntu on Xorg\" para permitir o controle remoto.", "Используется Wayland: войдите в сеанс «Ubuntu on Xorg», чтобы разрешить управление.", "Anda memakai Wayland: masuk dengan \"Ubuntu on Xorg\" agar dapat dikendalikan."],
        K::ControlTitle => ["Control another computer", "Điều khiển máy khác", "控制其他电脑", "他のコンピューターを操作", "다른 컴퓨터 제어", "Controlar otro equipo", "Contrôler un autre ordinateur", "Anderen Computer steuern", "Controlar outro computador", "Управлять другим компьютером", "Kendalikan komputer lain"],
        K::ControlDesc => ["Enter the partner's ID and password.", "Nhập ID và mật khẩu của máy đối tác.", "输入对方的 ID 和密码。", "相手の ID とパスワードを入力してください。", "상대방의 ID와 비밀번호를 입력하세요.", "Introduce el ID y la contraseña del otro equipo.", "Saisissez l'ID et le mot de passe du partenaire.", "Geben Sie ID und Passwort des Partners ein.", "Digite o ID e a senha do parceiro.", "Введите ID и пароль партнёра.", "Masukkan ID dan kata sandi mitra."],
        K::PartnerId => ["PARTNER ID", "ID ĐỐI TÁC", "对方 ID", "相手の ID", "상대방 ID", "ID DEL OTRO EQUIPO", "ID DU PARTENAIRE", "PARTNER-ID", "ID DO PARCEIRO", "ID ПАРТНЁРА", "ID MITRA"],
        K::PasswordHint => ["Password", "Mật khẩu", "密码", "パスワード", "비밀번호", "Contraseña", "Mot de passe", "Passwort", "Senha", "Пароль", "Kata sandi"],
        K::Connecting => ["Connecting…", "Đang kết nối…", "正在连接…", "接続しています…", "연결 중…", "Conectando…", "Connexion…", "Verbinde…", "Conectando…", "Подключение…", "Menghubungkan…"],
        K::Connect => ["Connect", "Kết nối", "连接", "接続", "연결", "Conectar", "Connecter", "Verbinden", "Conectar", "Подключиться", "Hubungkan"],
        K::ServerSettings => ["Server settings", "Cài đặt máy chủ", "服务器设置", "サーバー設定", "서버 설정", "Configuración del servidor", "Paramètres du serveur", "Servereinstellungen", "Configurações do servidor", "Настройки сервера", "Pengaturan server"],
        K::ServerHint => ["Leave empty = get the latest server address from GitHub automatically.", "Để trống = tự động lấy địa chỉ máy chủ mới nhất từ GitHub.", "留空 = 自动从 GitHub 获取最新服务器地址。", "空欄 = GitHub から最新のサーバーアドレスを自動取得します。", "비워 두면 GitHub에서 최신 서버 주소를 자동으로 가져옵니다.", "Vacío = obtener automáticamente la dirección más reciente del servidor desde GitHub.", "Vide = récupérer automatiquement la dernière adresse du serveur depuis GitHub.", "Leer = neueste Serveradresse automatisch von GitHub laden.", "Vazio = obter automaticamente o endereço mais recente do servidor no GitHub.", "Пусто = автоматически получать актуальный адрес сервера с GitHub.", "Kosongkan = ambil alamat server terbaru dari GitHub secara otomatis."],
        K::Optional => ["wss://… (optional)", "wss://… (tuỳ chọn)", "wss://…（可选）", "wss://…（任意）", "wss://… (선택 사항)", "wss://… (opcional)", "wss://… (facultatif)", "wss://… (optional)", "wss://… (opcional)", "wss://… (необязательно)", "wss://… (opsional)"],
        K::SaveReconnect => ["Save and reconnect", "Lưu và kết nối lại", "保存并重新连接", "保存して再接続", "저장 후 다시 연결", "Guardar y reconectar", "Enregistrer et reconnecter", "Speichern und neu verbinden", "Salvar e reconectar", "Сохранить и переподключиться", "Simpan dan hubungkan ulang"],
        K::Controlling => ["Controlling {0}", "Đang điều khiển {0}", "正在控制 {0}", "{0} を操作中", "{0} 제어 중", "Controlando {0}", "Contrôle de {0}", "Steuere {0}", "Controlando {0}", "Управление {0}", "Mengendalikan {0}"],
        K::Disconnect => ["Disconnect", "Ngắt kết nối", "断开连接", "切断", "연결 끊기", "Desconectar", "Déconnecter", "Trennen", "Desconectar", "Отключиться", "Putuskan"],
        K::ExitFullscreen => ["Exit full screen", "Thoát toàn màn hình", "退出全屏", "全画面を終了", "전체 화면 종료", "Salir de pantalla completa", "Quitter le plein écran", "Vollbild beenden", "Sair da tela cheia", "Выйти из полноэкранного режима", "Keluar layar penuh"],
        K::Fullscreen => ["Full screen", "Toàn màn hình", "全屏", "全画面", "전체 화면", "Pantalla completa", "Plein écran", "Vollbild", "Tela cheia", "Полный экран", "Layar penuh"],
        K::BeingControlled => ["● Your computer is being controlled by {0}", "● Máy của bạn đang được điều khiển bởi {0}", "● 你的电脑正在被 {0} 控制", "● このコンピューターは {0} に操作されています", "● 내 컴퓨터를 {0}이(가) 제어하고 있습니다", "● Tu equipo está siendo controlado por {0}", "● Votre ordinateur est contrôlé par {0}", "● Ihr Computer wird von {0} gesteuert", "● Seu computador está sendo controlado por {0}", "● Вашим компьютером управляет {0}", "● Komputer Anda sedang dikendalikan oleh {0}"],
        K::Copy => ["Copy", "Sao chép", "复制", "コピー", "복사", "Copiar", "Copier", "Kopieren", "Copiar", "Копировать", "Salin"],
        K::Copied => ["Copied", "Đã sao chép", "已复制", "コピーしました", "복사됨", "Copiado", "Copié", "Kopiert", "Copiado", "Скопировано", "Disalin"],
        K::CopyInvite => ["Copy ID and password", "Sao chép ID và mật khẩu", "复制 ID 和密码", "ID とパスワードをコピー", "ID와 비밀번호 복사", "Copiar ID y contraseña", "Copier l'ID et le mot de passe", "ID und Passwort kopieren", "Copiar ID e senha", "Копировать ID и пароль", "Salin ID dan kata sandi"],
        K::Invite => ["Uniview ID: {0}  Password: {1}", "Uniview ID: {0}  Mật khẩu: {1}", "Uniview ID：{0}  密码：{1}", "Uniview ID：{0}  パスワード：{1}", "Uniview ID: {0}  비밀번호: {1}", "Uniview ID: {0}  Contraseña: {1}", "Uniview ID : {0}  Mot de passe : {1}", "Uniview-ID: {0}  Passwort: {1}", "Uniview ID: {0}  Senha: {1}", "Uniview ID: {0}  Пароль: {1}", "Uniview ID: {0}  Kata sandi: {1}"],
        K::Language => ["Language", "Ngôn ngữ", "语言", "言語", "언어", "Idioma", "Langue", "Sprache", "Idioma", "Язык", "Bahasa"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codes_and_format() {
        assert_eq!(Lang::from_code("vi-VN"), Some(Lang::Vi));
        assert_eq!(Lang::from_code("zh_CN.UTF-8"), Some(Lang::Zh));
        assert_eq!(Lang::from_code("pt-BR"), Some(Lang::Pt));
        assert_eq!(Lang::from_code("xx"), None);
        set(Lang::En);
        assert_eq!(tf(K::ServerFail, &[&"x", &5]), "Can't reach the server (x), retrying in 5s");
        set(Lang::Ja);
        assert_eq!(tf(K::Controlling, &[&"123"]), "123 を操作中");
        // Every row has a placeholder count consistent with English
        for l in ALL {
            set(l);
            for k in [K::WebrtcError, K::SetupError, K::ConnectingTo, K::ServerNoResp, K::Controlling, K::BeingControlled, K::AskTitle, K::NewVersion, K::BrowseMore] {
                assert!(t(k).contains("{0}"), "{l:?} {k:?}");
            }
            assert!(t(K::ServerFail).contains("{0}") && t(K::ServerFail).contains("{1}"), "{l:?}");
        }
        set(Lang::En);
    }
}
