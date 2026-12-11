// Fixed little-endian wire format. Every aggregate owns its memory.
#include <cstdint>
#include <cstring>
#include <cmath>
#include <limits>
#include <stdexcept>
#include <string>
#include <tuple>
#include <vector>
#include <type_traits>
#include <utility>
static_assert(sizeof(double)==8 && std::numeric_limits<double>::is_iec559);
namespace composer_wire {
constexpr uint32_t LIMIT=1048576, ITEMS=4096, TEXT=65536;
struct Invalid {};
struct Reader {
    const uint8_t* p; uint32_t left;
    uint32_t nodes=0;
    void node(){if(++nodes>ITEMS) throw Invalid{};}
    uint64_t integer(unsigned n){
        if(left<n) throw Invalid{};
        uint64_t v=0;
        for(unsigned i=0;i<n;++i) v|=uint64_t(p[i])<<(8*i);
        p+=n;left-=n;return v;
    }
};
struct Writer {
    std::vector<uint8_t> bytes; uint32_t nodes=0;
    void node(){if(++nodes>ITEMS) throw Invalid{};}
    void integer(uint64_t v,unsigned n){
        if(bytes.size()>LIMIT-n) throw Invalid{};
        for(unsigned i=0;i<n;++i) bytes.push_back(uint8_t(v>>(8*i)));
    }
};
template<class T> struct Codec;
template<> struct Codec<int64_t>{
    static int64_t read(Reader& r){r.node();auto v=r.integer(8);return v<=INT64_MAX?int64_t(v):-1-int64_t(UINT64_MAX-v);}
    static void write(Writer& w,int64_t v){w.node();w.integer(uint64_t(v),8);}
};
template<> struct Codec<double>{
    static double read(Reader& r){r.node();auto v=r.integer(8);double x;std::memcpy(&x,&v,8);if(!std::isfinite(x))throw Invalid{};return x;}
    static void write(Writer& w,double x){w.node();if(!std::isfinite(x))throw Invalid{};uint64_t v;std::memcpy(&v,&x,8);w.integer(v,8);}
};
template<> struct Codec<bool>{
    static bool read(Reader& r){r.node();auto x=r.integer(1);if(x>1)throw Invalid{};return x!=0;}
    static void write(Writer& w,bool x){w.node();w.integer(x?1:0,1);}
};
template<> struct Codec<std::string>{
    static std::string read(Reader& r){
        r.node();auto n=r.integer(4);if(n>TEXT||n>r.left)throw Invalid{};
        std::string s(reinterpret_cast<const char*>(r.p),size_t(n));r.p+=n;r.left-=uint32_t(n);return s;
    }
    static void write(Writer& w,const std::string& s){
        w.node();if(s.size()>TEXT)throw Invalid{};
        w.integer(s.size(),4);if(s.size()>LIMIT-w.bytes.size())throw Invalid{};
        w.bytes.insert(w.bytes.end(),s.begin(),s.end());
    }
};
template<class T> struct Codec<std::vector<T>>{
    static std::vector<T> read(Reader& r){
        r.node();auto n=r.integer(4);if(n>ITEMS-r.nodes)throw Invalid{};
        std::vector<T> v;v.reserve(size_t(n));for(uint64_t i=0;i<n;++i)v.push_back(Codec<T>::read(r));return v;
    }
    static void write(Writer& w,const std::vector<T>& v){
        w.node();if(v.size()>ITEMS-w.nodes)throw Invalid{};
        w.integer(v.size(),4);for(const auto& item:v)Codec<T>::write(w,item);
    }
};
template<class... T> struct Codec<std::tuple<T...>>{
    static std::tuple<T...> read(Reader& r){r.node();return std::tuple<T...>{Codec<T>::read(r)...};}
    static void write(Writer& w,const std::tuple<T...>& v){
        w.node();std::apply([&](const auto&... item){(Codec<T>::write(w,item),...);},v);
    }
};
}
