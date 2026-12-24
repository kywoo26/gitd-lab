//! One registration per command. Both crates declare their command modules
//! from these rows. Each consumer expands only its own side of the row.

#[doc(hidden)]
#[macro_export]
macro_rules! gitd_commands {
    ($consumer:ident) => {
        $consumer! {
            (args, repo, cwd, request)
            rev_parse "rev-parse" => rev_parse::parse(args);
                RevParseRev(rev: Rev) => rev_parse::revision(rev, repo);
                | RevParse(parts: Vec<RevParsePart>) => rev_parse::answer(parts, repo, cwd);
            symbolic_ref "symbolic-ref" => symbolic_ref::parse(args);
                SymbolicRef => symbolic_ref::answer(repo);
            merge_base "merge-base" => merge_base::parse(args).map(Form::MergeBase);
                MergeBase(revs: [Rev; 2]) => merge_base::answer(revs, repo);
            rev_list "rev-list" => rev_list::parse(args).map(Form::RevList);
                RevList(list: RevList) => rev_list::answer(list, repo, cwd);
            cat_file "cat-file" => cat_file::parse(args);
                CatFile(target: CatFile) => cat_file::answer(target, repo);
            show "show" => show::parse(args);
                Show(target: Show) => show::answer(target, repo, cwd);
            log "log" => log::parse(args).map(Form::Log);
                Log(log: Log) => log::answer(log, repo);
            for_each_ref "for-each-ref" => for_each_ref::parse(args).map(Form::ForEachRef);
                ForEachRef(refs: ForEachRef) => for_each_ref::answer(refs, repo);
            status "status" => status::parse(args).map(Form::Status);
                Status(status: Status) => status::answer(status, repo, request);
            ls_tree "ls-tree" => ls_tree::parse(args);
                LsTree(tree: LsTree) => ls_tree::answer(tree, repo, cwd);
            ls_files "ls-files" => ls_files::parse(args);
                LsFilesOthers(nul: bool) => ls_files::others(*nul, repo, cwd);
                | LsFilesStage(files: LsFiles) => ls_files::answer(files, repo, cwd);
            diff "diff" => diff::parse(args);
                DiffNameStatus => diff::answer(repo, request);
                | DiffNames(names: DiffNames) => diff::names(names, repo, cwd, request);
            config_get "config" => config_get::parse(args).map(Form::ConfigGet);
                ConfigGet(key: ConfigGet) => config_get::answer(key, repo);
            submodule_status "submodule" => submodule_status::parse(args);
                SubmoduleStatus => submodule_status::answer(repo, cwd);
        }
    };
}
