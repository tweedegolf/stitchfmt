" Run from the repository root with Vim's user configuration disabled.
set encoding=utf-8
let $PATH = getcwd() . '/target/debug:' . $PATH
source editors/vim/stitchfmt.vim

" Use the current buffer, even when the file on disk has different content.
function! s:check_buffer(dir) abort
  let path = a:dir . "/user's page.html"
  call writefile(["filter_spacing='spaced'"], a:dir . '/stitchfmt.toml')
  call writefile(['on disk'], path)
  execute 'edit ' . fnameescape(path)
  call setline(1, '<div><p>😊 {{n|trim}}</p></div>')
  Stitchfmt
  call assert_equal(['<div>', '  <p>😊 {{ n | trim }}</p>', '</div>'], getline(1, '$'))
  call assert_equal(['on disk'], readfile(path))
  let tick = b:changedtick
  Stitchfmt
  call assert_equal(tick, b:changedtick)
endfunction

" A short opening tag may collapse to one line without consuming trailing blanks.
function! s:check_shorter_output() abort
  enew!
  call setline(1, ['<input', ' name="x"', ' value="{{x}}">', ''])
  setlocal noendofline
  Stitchfmt
  call assert_equal(['<input name="x" value="{{ x }}">', ''], getline(1, '$'))
  call assert_false(&l:endofline)
endfunction

" A parse failure must leave the buffer and its modification state alone.
function! s:check_error() abort
  enew!
  call setline(1, '{% if %}')
  let tick = b:changedtick
  try
    Stitchfmt
    call assert_report('expected a formatter error')
  catch
    call assert_true(stridx(v:exception, '<stdin>:1:') >= 0, v:exception)
  endtry
  call assert_equal(tick, b:changedtick)
  call assert_equal(['{% if %}'], getline(1, '$'))
endfunction

let s:dir = tempname()
call mkdir(s:dir)
try
  call s:check_buffer(s:dir)
  call s:check_shorter_output()
  call s:check_error()
catch
  call assert_report(v:throwpoint . ' ' . v:exception)
finally
  call delete(s:dir, 'rf')
endtry
if !empty(v:errors)
  call writefile(v:errors, '/dev/stderr')
  cquit
endif
qa!
