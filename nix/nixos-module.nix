{ config, lib, pkgs, ... }:

with lib;

let
  cfg = config.services.cyber-note;
  isDefaultUser = cfg.web.user == "cyber-note";
  isDefaultDataDir = cfg.web.dataDir == "/var/lib/cyber-note";
in {
  options.services.cyber-note = {
    enable = mkEnableOption "Cyber-NOte (a) 密碼學安全筆記與雲端同步系統";

    package = mkOption {
      type = types.package;
      default = pkgs.cyber-note or (pkgs.callPackage ./package.nix { });
      defaultText = literalExpression "pkgs.cyber-note";
      description = "使用的 Cyber-NOte 軟體包。";
    };

    enableGpgAgent = mkOption {
      type = types.bool;
      default = true;
      description = ''
        自動在 NixOS 啟用並正確調配 GnuPG Agent 與 pinentry-curses 互動式終端口令輸入。
        同時於互動式 Shell 自動設定 GPG_TTY，避免加密/解密卡死。
      '';
    };

    configFile = mkOption {
      type = types.nullOr types.str;
      default = null;
      description = "選填：覆蓋統一設定檔路徑 (A_CONFIG)，可指向只讀的 /nix/store 路徑以進行聲明式配置。";
    };

    tokenFile = mkOption {
      type = types.nullOr types.str;
      default = null;
      description = "選填：指定 GitHub Token 檔案路徑 (A_TOKEN_FILE)，相容 sops-nix / agenix / systemd LoadCredential。";
    };

    web = {
      enable = mkOption {
        type = types.bool;
        default = false;
        description = "是否將 Cyber-NOte Web 網頁端管理後台註冊為 Systemd 常駐守護行程服務。";
      };

      host = mkOption {
        type = types.str;
        default = "127.0.0.1";
        description = "Cyber-NOte Web 儀表板監聽位址（預設僅綁定本機 127.0.0.1，如需區網存取請改為 0.0.0.0）。";
      };

      port = mkOption {
        type = types.port;
        default = 3000;
        description = "Cyber-NOte Web 儀表板監聽的 HTTP 埠號。";
      };

      openFirewall = mkOption {
        type = types.bool;
        default = false;
        description = "是否自動在 NixOS 防火牆 (networking.firewall) 放行 Web 管理埠。";
      };

      user = mkOption {
        type = types.str;
        default = "cyber-note";
        description = "執行 Web 服務的使用者帳號。預設自動建立最小權限的 cyber-note 系統帳號，亦可指定為個人登入帳號。";
      };

      group = mkOption {
        type = types.str;
        default = "cyber-note";
        description = "執行 Web 服務的群組名稱（搭配預設使用者自動建立）。";
      };

      dataDir = mkOption {
        type = types.str;
        default = "/var/lib/cyber-note";
        description = "Cyber-NOte Web 服務的工作、設定與狀態目錄。";
      };

      noteDir = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "選填：覆蓋筆記存儲目錄 (A_NOTE_DIR)。留空則使用 dataDir/notes 或設定檔預設值。";
      };
    };
  };

  config = mkIf cfg.enable {
    # 1. 注入全域系統指令：系統所有使用者皆可直接在終端執行 a 與 cyber-note
    environment.systemPackages = [ cfg.package ];

    # 2. 自動配置 NixOS GPG 代理與 GPG_TTY（嚴格遵循密碼學分離，不劫持 SSH agent）
    programs.gnupg.agent = mkIf cfg.enableGpgAgent {
      enable = true;
      pinentryPackage = mkDefault pkgs.pinentry-curses;
      enableSSHSupport = mkDefault false;
    };

    environment.interactiveShellInit = mkIf cfg.enableGpgAgent ''
      if [ -t 0 ] && [ -z "''${GPG_TTY:-}" ] && command -v tty >/dev/null 2>&1; then
        export GPG_TTY="$(tty 2>/dev/null || true)"
      fi
    '';

    # 3. 最小權限系統使用者與群組 (僅於使用預設 cyber-note 帳號時自動建立)
    users.users = mkIf (cfg.web.enable && isDefaultUser) {
      cyber-note = {
        isSystemUser = true;
        group = cfg.web.group;
        home = cfg.web.dataDir;
        createHome = true;
        description = "Cyber-NOte Web Management Engine service user";
      };
    };

    users.groups = mkIf (cfg.web.enable && isDefaultUser && cfg.web.group == "cyber-note") {
      cyber-note = { };
    };

    # 4. 自訂資料目錄建立權限 (當 dataDir 非預設 /var/lib/cyber-note 時)
    systemd.tmpfiles.rules = mkIf (cfg.web.enable && !isDefaultDataDir) [
      "d '${cfg.web.dataDir}' 0700 ${cfg.web.user} ${cfg.web.group} -"
    ];

    # 5. 防火牆放行設定
    networking.firewall.allowedTCPPorts = mkIf (cfg.web.enable && cfg.web.openFirewall) [
      cfg.web.port
    ];

    # 6. Systemd 守護服務 (當 cfg.web.enable = true 時)
    systemd.services.cyber-note-web = mkIf cfg.web.enable {
      description = "Cyber-NOte Web Management Engine Daemon";
      after = [ "network.target" ];
      wantedBy = [ "multi-user.target" ];

      environment = {
        PORT = toString cfg.web.port;
        CYBER_NOTE_BIND = cfg.web.host;
      } // optionalAttrs isDefaultUser {
        HOME = cfg.web.dataDir;
        XDG_CONFIG_HOME = "${cfg.web.dataDir}/.config";
        XDG_DATA_HOME = cfg.web.dataDir;
        XDG_STATE_HOME = cfg.web.dataDir;
      } // optionalAttrs (isDefaultUser && isDefaultDataDir) {
        XDG_RUNTIME_DIR = "/run/cyber-note";
      } // optionalAttrs (cfg.configFile != null) {
        A_CONFIG = cfg.configFile;
      } // optionalAttrs (cfg.tokenFile != null) {
        A_TOKEN_FILE = cfg.tokenFile;
      } // optionalAttrs (cfg.web.noteDir != null) {
        A_NOTE_DIR = cfg.web.noteDir;
      };

      serviceConfig = {
        Type = "simple";
        User = cfg.web.user;
        WorkingDirectory = cfg.web.dataDir;
        ExecStart = "${cfg.package}/bin/a --web --port ${toString cfg.web.port} --no-open";
        Restart = "on-failure";
        RestartSec = "5s";
        ProtectSystem = "strict";
        PrivateTmp = true;
        NoNewPrivileges = true;
        ReadWritePaths = [ cfg.web.dataDir ];
      } // optionalAttrs isDefaultUser {
        ProtectHome = "read-only";
      } // optionalAttrs isDefaultDataDir {
        StateDirectory = "cyber-note";
        StateDirectoryMode = "0700";
        RuntimeDirectory = "cyber-note";
        RuntimeDirectoryMode = "0700";
      } // optionalAttrs (isDefaultUser && cfg.web.group != "") {
        Group = cfg.web.group;
      };
    };
  };
}
