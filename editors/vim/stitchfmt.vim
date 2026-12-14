" Build a shell command for the active buffer, including its path when available.
function! s:command() abort
  let cmd = 'stitchfmt --stdin'
  if !empty(bufname('%'))
    let cmd .= ' --stdin-filepath ' . shellescape(expand('%:p'))
  endif
  return cmd
endfunction

" Replace all lines in one undo step, preserving the viewport and registers.
function! s:replace(lines) abort
  let view = winsaveview()
  try
    call setline(1, a:lines)
    if line('$') > len(a:lines)
      undojoin
      call deletebufline(bufnr('%'), len(a:lines) + 1, '$')
    endif
  finally
    call winrestview(view)
  endtry
endfunction

" Keep errors out of the buffer and avoid marking unchanged text as modified.
function! s:format() abort
  if !&l:modifiable
    throw 'stitchfmt: buffer is not modifiable'
  endif
  let source = getline(1, '$')
  let result = systemlist(s:command(), bufnr('%'))
  if v:shell_error
    throw 'stitchfmt: ' . join(result, "\n")
  endif
  if !empty(result) && result !=# source
    call s:replace(result)
  endif
endfunction

command! Stitchfmt call <SID>format()
