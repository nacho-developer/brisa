# Brisa: integración con zsh. Se carga mediante ZDOTDIR, restaura el entorno
# original, ejecuta el .zshenv del usuario y añade los ganchos de bloques.
if [[ -n "${BRISA_ZDOTDIR+x}" ]]; then
  export ZDOTDIR="$BRISA_ZDOTDIR"
  unset BRISA_ZDOTDIR
else
  unset ZDOTDIR
fi
typeset -g _brisa_token=$BRISA_TOKEN
unset BRISA_TOKEN
typeset -g _brisa_bin=$BRISA_BIN
unset BRISA_BIN
typeset -g _brisa_claude=$BRISA_CLAUDE
unset BRISA_CLAUDE
typeset -g _brisa_suggest=$BRISA_SUGGEST
unset BRISA_SUGGEST
typeset -gA _brisa_color=(${=BRISA_COLORS})
unset BRISA_COLORS
[[ -r "${ZDOTDIR:-$HOME}/.zshenv" ]] && source "${ZDOTDIR:-$HOME}/.zshenv"

if [[ -o interactive && -n $_brisa_token ]]; then
  zmodload zsh/datetime 2>/dev/null
  typeset -gi _brisa_n=0
  typeset -g _brisa_t='' _brisa_ctx='' _brisa_branch='' _brisa_node='' _brisa_first=1

  # Rama y versión de Node leyendo archivos: sin lanzar procesos.
  _brisa_project() {
    _brisa_branch='' _brisa_node=''
    local d=$PWD g='' h='' pkg=''
    while true; do
      [[ -f $d/package.json ]] && pkg=1
      if [[ -e $d/.git ]]; then
        g=$d/.git
        if [[ -f $g ]]; then
          read -r h < $g
          g=${h#gitdir: }
          [[ $g == /* ]] || g=$d/$g
        fi
        [[ -r $g/HEAD ]] && read -r h < $g/HEAD && case $h in
          ('ref: refs/heads/'*) _brisa_branch=${h#ref: refs/heads/} ;;
          (*) _brisa_branch=${h[1,7]} ;;
        esac
        break
      fi
      [[ $d == / || -z $d ]] && break
      d=${d:h}
    done
    if [[ -n $pkg && -n ${commands[node]} ]]; then
      local bin=${commands[node]:A}
      if [[ $bin =~ '/(v[0-9]+\.[0-9]+\.[0-9]+)/' ]]; then
        _brisa_node=$match[1]
      else
        # Instalación sin versión en la ruta: se pregunta una vez por binario.
        [[ $bin == $_brisa_node_bin ]] || { typeset -g _brisa_node_bin=$bin _brisa_node_v="$(node -v 2>/dev/null)" }
        _brisa_node=$_brisa_node_v
      fi
    fi
  }

  _brisa_preexec() {
    emulate -L zsh
    _brisa_t=$EPOCHREALTIME
    # Cierra la marca de la orden: lo que venga ahora ya es salida.
    print -rn -- $'\e]8;;\a'
    # La orden entera, para copiarla o repetirla desde su bloque.
    local full=${1%$'\n'}
    full=${full//\%/%25}
    full=${full//;/%3B}
    full=${full//$'\n'/%0A}
    full=${full//$'\t'/%09}
    [[ -n $full && $#full -le 20000 && $full != *[[:cntrl:]]* ]] &&
      print -rn -- $'\e]2;brisa-'"$_brisa_token;cmd;$full"$'\a'
    local cmd=${1%%$'\n'*}
    print -rn -- $'\e]2;brisa-'"$_brisa_token;run;${(V)cmd[1,120]}"$'\a'
  }

  _brisa_stash() {
    [[ $KEYMAP == vicmd ]] && zle vi-insert
    [[ -n $PREBUFFER$BUFFER ]] && zle push-input
    return 0
  }

  # El prompt es una línea de contexto (marcada con un hipervínculo OSC 8 que
  # lleva el resultado del comando anterior) y debajo la línea de edición, con
  # otra marca que permite saber dónde acaba la orden y empieza su salida.
  _brisa_precmd() {
    local code=$? subst=''
    [[ -o prompt_subst ]] && subst=1
    if [[ -n $_brisa_first ]]; then
      # Secuencia privada: aparta lo escrito, que vuelve en el siguiente prompt.
      zle -N _brisa_stash
      local map
      for map in main emacs viins vicmd; do bindkey -M $map $'\e[9001~' _brisa_stash; done
    fi
    emulate -L zsh
    local ms=0 meta=first
    if [[ -n $_brisa_t ]]; then
      ms=$(( (EPOCHREALTIME - _brisa_t) * 1000 )); ms=${ms%%.*}
      meta="$code:$ms"
    elif [[ -z $_brisa_first ]]; then
      meta=empty
    fi
    _brisa_t='' _brisa_first=''
    (( _brisa_n++ ))
    (( $+functions[_brisa_trap_off] )) && _brisa_trap_off
    if [[ -z $_brisa_color_on ]]; then
      typeset -g _brisa_color_on=1
      _brisa_color_init
    fi
    if [[ -n $_brisa_suggest ]]; then
      _brisa_suggest=''
      _brisa_suggest_init
    fi
    local id="$$-$_brisa_n" dir="${(V)${(D)PWD}}"
    _brisa_project
    local branch=${${(V)_brisa_branch}//;/,}
    # La ruta se acorta por la izquierda para que quepan la rama y la duración.
    local short=$dir room=$(( COLUMNS - ${#_brisa_node} - ${#branch} - 22 ))
    (( room < 12 )) && room=12
    (( ${#short} > room )) && short="…${short[-room,-1]}"
    _brisa_ctx="${_brisa_node:+$_brisa_node }$short${branch:+ git:($branch)}"
    _brisa_ctx=${_brisa_ctx//\%/%%}
    print -rn -- $'\e]2;brisa-'"$_brisa_token;prompt;$id;$meta;$_brisa_node;$branch;$dir"$'\a'

    # Con prompt_subst, una rama llamada $(orden) se ejecutaría: se pasa por variable.
    local ctx=$_brisa_ctx
    [[ -n $subst ]] && ctx='${_brisa_ctx}'
    PROMPT=$'%{\e]8;id=b'"$id"$';brisa:'"$meta"$'\a%}%F{246}'"$ctx"$'%f%{\e]8;;\a%}\n%{\e]8;;brisa-cmd:\a%}'
    RPROMPT=''
    (( ${+PROMPT_EOL_MARK} )) || typeset -g PROMPT_EOL_MARK=''
    # El comando se escribe en negrita, y así queda en su bloque.
    (( ${+zle_highlight} )) || typeset -ga zle_highlight=(default:bold)

    # Seguir siendo el último gancho, después de los temas que rehacen PROMPT.
    [[ ${precmd_functions[-1]} == _brisa_precmd ]] ||
      precmd_functions=(${precmd_functions:#_brisa_precmd} _brisa_precmd)
  }
  # Al abrir una sesión de Claude Code se le añaden, solo para ella:
  # - una «status line», la única vía por la que comunica los límites del plan
  #   (salvo que ya haya una configurada);
  # - ganchos para saber cuándo acaba un turno o espera permiso. Los ganchos se
  #   suman a los que ya existan.
  if [[ -n $_brisa_bin && $_brisa_bin != *[\'\"\\]* ]]; then
    claude() {
      local f add='' line=${(M)_brisa_claude:#*usage*} bin="'$_brisa_bin'"
      # `claude mcp`, `claude update`...: subórdenes, no sesiones.
      if [[ $1 =~ '^[a-z][a-z-]*$' || " $*" == *' --settings'* ]]; then
        command claude "$@"
        return
      fi
      for f in ${CLAUDE_CONFIG_DIR:-$HOME/.claude}/settings.json .claude/settings.json .claude/settings.local.json; do
        [[ -n $line && -r $f && "$(<$f)" == *'"statusLine"'* ]] && line=''
      done
      [[ -n $line ]] && add="\"statusLine\":{\"type\":\"command\",\"command\":\"$bin --claude-status\"}"
      if [[ $_brisa_claude == *notify* ]]; then
        local hook="\"hooks\":[{\"type\":\"command\",\"timeout\":5,\"command\":\"$bin --claude-hook"
        add+="${add:+,}\"hooks\":{\"Stop\":[{$hook done\"}]}],\"Notification\":[{\"matcher\":\"permission_prompt\",$hook wait\"}]}]}"
      fi
      if [[ -n $add ]]; then
        command claude --settings "{$add}" "$@"
      else
        command claude "$@"
      fi
    }
  fi

  # ---- Color de lo que se escribe
  # Los nombres y tonos vienen de src/tint.rs; `.ext` es el de cada tipo de archivo.

  # Deja en REPLY el color de una ruta que existe, o nada.
  _brisa_path_color() {
    emulate -L zsh
    REPLY=''
    local p=$1
    [[ $p == \~(|/*) ]] && p=$HOME${p#\~}
    p=${(Q)p}
    [[ -n $p && ( -e $p || -L $p ) ]] || return
    if [[ -d $p ]]; then
      REPLY=$_brisa_color[dir]
    else
      local ext=".${(L)p:e}"
      REPLY=${_brisa_color[$ext]:-$_brisa_color[file]}
    fi
  }

  _brisa_paint() {
    emulate -L zsh
    setopt extendedglob
    region_highlight=("${(@)region_highlight:#*memo=brisa*}")
    [[ $CONTEXT == start && -n $BUFFER ]] && (( $#BUFFER <= 2000 )) || return 0
    local rest=$BUFFER tok pre c name REPLY
    # want: qué toca ahora (cmd o arg). redir: el archivo de una redirección.
    local want=cmd cmd='' sub='' redir='' loose=''
    integer at=0 len typing
    for tok in "${(@Z+C+)BUFFER}"; do
      pre=${(M)rest##([[:space:]]|\\$'\n')#}
      if [[ $tok == ';' && $pre == *$'\n'* && ${rest[$#pre+1]} != ';' ]]; then
        want=cmd redir='' loose=''
        continue
      fi
      (( at += $#pre, len = $#tok ))
      rest=${rest[$#pre+1,-1]}
      [[ ${rest[1,len]} == "$tok" ]] || return 0
      rest=${rest[len+1,-1]}
      # La palabra que se está escribiendo todavía puede acabar siendo otra.
      (( typing = CURSOR == at + len ))
      c=''
      case $tok in
        ('|'|'||'|'&&'|'&'|'|&'|'&!'|'&|'|';'|';;'|'('|'{'|'!')
          c=op want=cmd redir='' loose='' ;;
        (')'|'}') c=op want=arg ;;
        ('#'*) c=note ;;
        ([0-9]#[\<\>]*~*\(*)
          c=op
          case $tok in
            (*'>>'*) redir=file ;;
            (*\>|*\>\|) redir=over ;;
            (*'<<'*) redir=text ;;
            (*) redir=file ;;
          esac ;;
        (*)
          if [[ -n $redir ]]; then
            _brisa_path_color "$tok"
            c=$REPLY
            # `>` sobre un archivo que ya existe: se va a perder lo que tiene.
            name=${(Q)tok}
            [[ $tok == \~/* ]] && name=$HOME${name#\~}
            [[ $redir == over && -s $name && -f $name ]] && c=warn
            redir=''
          elif [[ $want == cmd ]]; then
            name=${(Q)tok}
            if [[ $tok == [[:alpha:]_][[:alnum:]_]#(|+)=* ]]; then
              c=var
            elif [[ $tok == -* ]]; then
              c=opt loose=1
            elif [[ $tok == (sudo|doas) ]]; then
              c=warn
            elif [[ $tok == (command|builtin|exec|env|nohup|time|noglob|nocorrect|nice|caffeinate) ]]; then
              c=sub
            elif (( $reswords[(Ie)$tok] )); then
              c=op
              [[ $tok == (for|foreach|select|case|function|repeat|\[\[) ]] && want=arg cmd=$tok sub=-
            else
              want=arg cmd=${name:t} sub=''
              if (( $+aliases[$name] || $+functions[$name] || $+builtins[$name] || $+commands[$name] )); then
                c=cmd
              elif [[ $tok == [\$\`]* ]]; then
                c=var
              elif [[ $tok == (*/*|\~) ]]; then
                _brisa_path_color "$tok"
                [[ $tok == \~/* ]] && name=$HOME${name#\~}
                c=$REPLY
                [[ -f $name && -x $name ]] && c=cmd
                [[ -z $c ]] && (( ! typing )) && c=bad
              elif [[ -z $loose && $tok != *[\(\)\*\?=]* ]]; then
                # Rojo solo cuando ya no puede ser el principio de ninguna orden.
                (( typing )) && [[ -n ${commands[(i)${(b)name}*]}${aliases[(i)${(b)name}*]}${functions[(i)${(b)name}*]}${builtins[(i)${(b)name}*]} ]] || c=bad
              fi
            fi
          elif [[ $tok == -* ]]; then
            c=opt
            case $cmd:$tok in
              (rm:-[^-]#[rRf]*|rm:--(recursive|force)) c=bad ;;
              (git:(--force*|--hard|--no-verify|-f|-D)) c=warn ;;
              (*:(--force|--hard|--no-preserve-root)) c=warn ;;
            esac
          elif [[ $tok == (http|https)://* ]]; then
            c=url
          elif [[ -z $sub && $tok == [[:alpha:]][[:alnum:]:_-]# &&
                  $cmd == (git|cargo|npm|pnpm|yarn|bun|docker|kubectl|brew|gh|go|rustup|uv|pip|pip3|systemctl|launchctl|vercel) ]]; then
            c=sub sub=$tok
          else
            _brisa_path_color "$tok"
            c=$REPLY
            if [[ -n $c ]]; then
              # Lo que se va a borrar, en rojo.
              [[ $cmd == (rm|rmdir|unlink) ]] && c=bad
            elif [[ $tok == [\"\']* || $tok == \$[\"\']* ]]; then
              c=str
            elif [[ $tok == *[\$\`\*\?]* ]]; then
              c=var
            fi
          fi ;;
      esac
      [[ -n $c && $c != \#* ]] && c=$_brisa_color[$c]
      [[ -n $c ]] && region_highlight+=("$at $(( at + len )) fg=$c,bold memo=brisa")
      (( at += len ))
    done
    return 0
  }

  _brisa_color_init() {
    emulate -L zsh
    (( $#_brisa_color )) || return 0
    # Si ya hay un plugin que colorea la línea, manda él.
    (( $+functions[_zsh_highlight] || $+FAST_HIGHLIGHT )) && return 0
    autoload -Uz is-at-least add-zle-hook-widget
    # `memo` permite reconocer lo nuestro; existe desde zsh 5.9.
    is-at-least 5.9 && zmodload zsh/parameter && add-zle-hook-widget line-pre-redraw _brisa_paint
  }

  # ---- Sugerencia en gris a continuación de lo escrito
  typeset -g _brisa_ghost='' _brisa_hl='' _brisa_tab='' _brisa_tab_on=''
  typeset -gA _brisa_keys

  # Deja en REPLY lo que falta por escribir, o nada.
  _brisa_guess() {
    emulate -L zsh
    setopt extendedglob
    REPLY=''
    local h pat="${(b)BUFFER}?*~*"$'\n'"*"
    # 1. La orden más reciente del historial que empieza igual.
    h=${history[(r)$pat]}
    if [[ $h == cd\ * ]]; then
      # Un `cd` relativo puede no existir en esta carpeta.
      local to=${(Q)h#cd }
      [[ $to == \~(|/*) ]] && to=$HOME${to#\~}
      [[ $to == - || -d $to ]] || h=''
    fi
    if [[ -n $h ]]; then
      REPLY=${h#"$BUFFER"}
      return
    fi
    local word=${BUFFER##*[^\\][[:space:]]}
    [[ -z $word || $word == *[\'\"\$\`\*\?\[\]\{\}\(\)\<\>\|\;\&\#]* ]] && return
    # 2. El nombre de una orden: la más corta que encaje.
    if [[ $word == $BUFFER && $word != */* ]]; then
      (( $#word < 2 || $+commands[$word] || $+aliases[$word] || $+functions[$word] || $+builtins[$word] )) && return
      local c best=''
      for c in ${(ok)aliases[(I)${(b)word}*]} ${(ok)builtins[(I)${(b)word}*]} ${(ok)commands[(I)${(b)word}*]}; do
        [[ -z $best || $#c -lt $#best ]] && best=$c
      done
      REPLY=${best#"$word"}
      return
    fi
    # 3. Archivos: solo hasta donde coinciden todos los candidatos.
    local typed=${(Q)word} base f common
    base=$typed
    [[ $base == \~/* ]] && base=$HOME${base#\~}
    local -a found
    if [[ $BUFFER == cd\ * ]]; then
      found=(${(b)~base}*(N-/))
    else
      found=(${(b)~base}*(N))
    fi
    (( $#found )) || return
    common=$found[1]
    for f in $found; do
      while [[ $f != "$common"* ]]; do common=${common[1,-2]}; done
      [[ $common == "$base" ]] && break
    done
    (( $#found == 1 )) && [[ -d $common ]] && common+=/
    common=${common#"$base"}
    # (q) convierte el texto vacío en '': de ahí la primera condición.
    [[ -z $common || $common == *[[:cntrl:]]* ]] || REPLY=${(q)common}
  }

  _brisa_ghost_clear() {
    # zsh reescribe la entrada a su manera: se busca por el color.
    [[ -n $_brisa_hl ]] && region_highlight=("${(@)region_highlight:#*fg=242*}")
    [[ -n $_brisa_ghost && $POSTDISPLAY == "$_brisa_ghost" ]] && POSTDISPLAY=''
    _brisa_ghost='' _brisa_hl=''
    # Sin sugerencia, Tab es exactamente el de siempre (menús incluidos).
    if [[ -n $_brisa_tab_on ]]; then
      bindkey -- $'\t' $_brisa_tab
      _brisa_tab_on=''
    fi
    return 0
  }

  _brisa_ghost_draw() {
    _brisa_ghost_clear
    [[ $CONTEXT == start && -n $BUFFER && $CURSOR == $#BUFFER && -z $POSTDISPLAY ]] || return 0
    [[ $BUFFER != *$'\n'* && $LASTWIDGET != "$_brisa_tab" ]] || return 0
    # Tras completar, recorrer el historial o pegar texto no se sugiere nada.
    [[ $LASTWIDGET != *(history|search)* ]] && (( ! PENDING )) || return 0
    local REPLY
    _brisa_guess
    [[ -n $REPLY ]] || return 0
    _brisa_ghost=$REPLY
    POSTDISPLAY=$REPLY
    # Brisa reconoce este color (theme::GHOST) para no contarlo como texto escrito.
    _brisa_hl="$#BUFFER $(( $#BUFFER + $#POSTDISPLAY )) fg=242,nobold"
    region_highlight+=("$_brisa_hl")
    bindkey -- $'\t' _brisa_accept
    _brisa_tab_on=1
  }

  # Tab, → y Fin aceptan la sugerencia; sin ella hacen lo de siempre.
  _brisa_accept() {
    if [[ -n $_brisa_ghost && $CURSOR == $#BUFFER ]]; then
      local add=$_brisa_ghost
      _brisa_ghost_clear
      BUFFER+=$add
      CURSOR=$#BUFFER
      return 0
    fi
    zle ${_brisa_keys[${(V)KEYS}]:-end-of-line}
  }
  _brisa_line_init() {
    # Con ⌃C zsh no avisa: sin esto la sugerencia quedaría escrita en el bloque.
    if (( ! $+functions[TRAPINT] )) && [[ "$(trap)" != *INT* ]]; then
      TRAPINT() {
        zle && zle _brisa_ghost_clear
        return $(( 128 + $1 ))
      }
      typeset -g _brisa_trap=1
    fi
  }
  _brisa_trap_off() {
    [[ -n $_brisa_trap ]] && unfunction TRAPINT 2>/dev/null
    typeset -g _brisa_trap=''
  }
  _brisa_line_finish() {
    _brisa_ghost_clear
    _brisa_trap_off
  }

  # En el primer prompt, cuando ya se han cargado los plugins y atajos propios.
  _brisa_suggest_init() {
    (( $+functions[_zsh_autosuggest_start] )) && return
    autoload -Uz add-zle-hook-widget && add-zle-hook-widget line-pre-redraw _brisa_ghost_draw 2>/dev/null || return
    add-zle-hook-widget line-init _brisa_line_init
    add-zle-hook-widget line-finish _brisa_line_finish
    zle -N _brisa_accept
    zle -N _brisa_ghost_clear
    local k old
    old=${"$(bindkey -- $'\t')"##* }
    _brisa_tab=${${old:#undefined-key}:-expand-or-complete}
    # ⇧Tab: completar aunque haya sugerencia. Si ya tiene un uso, se respeta.
    [[ "$(bindkey -- $'\e[Z')" == *undefined-key ]] && bindkey -- $'\e[Z' $_brisa_tab
    for k in $'\e[C' $'\eOC' $'\e[F' $'\eOF' $'\C-e'; do
      old=${"$(bindkey -- "$k")"##* }
      if [[ $old == undefined-key ]]; then
        old=end-of-line
        [[ $k == *C ]] && old=forward-char
      fi
      _brisa_keys[${(V)k}]=$old
      bindkey -- "$k" _brisa_accept
    done
  }

  typeset -ga precmd_functions preexec_functions
  precmd_functions+=(_brisa_precmd)
  preexec_functions+=(_brisa_preexec)
fi
